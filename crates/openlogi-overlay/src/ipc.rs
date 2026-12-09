//! The overlay's IPC client: connecting to the agent, receiving ring
//! invocations, and reporting what the user does with them.
//!
//! Reporting is not fire-and-forget. A hover that never lands leaves the ring
//! showing the wrong slot, and a dropped activation loses the user's click
//! outright — so terminal commands retry until the session's own deadline. A
//! newer command for the same ring supersedes a stalled one rather than
//! queueing behind it, which is what keeps the ring responsive when the agent
//! is briefly slow.

use std::{
    collections::VecDeque,
    future::Future,
    pin::Pin,
    time::{Duration, Instant},
};

use openlogi_core::action_ring::DISPLAY_LIFETIME;
use openlogi_core::binding::ActionRingSlot;
use openlogi_ipc::client::{self, ConnectError, Observer, Stamped};
use openlogi_ipc::{
    ActionRingInvocation, AgentClient, BacklightObservation, ClientKind, ClipboardObservation,
    LockKeyObservation, NoticeObservation, RingObservation, SnapOverlayObservation,
};
use succession::Standing;
use tarpc::context;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::clipboard;
use crate::session::allegiance;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OverlayCommand {
    /// The pointer moved onto `slot`, or off every slot when `None`.
    Hover {
        session_id: u64,
        slot: Option<ActionRingSlot>,
    },
    Activate {
        session_id: u64,
        slot: ActionRingSlot,
    },
    Cancel {
        session_id: u64,
    },
    /// A click on a tile of the click-mode switcher canvas.
    PickSwitcherTile {
        row: u16,
        slot: u16,
    },
    /// The click-mode switcher's Close button.
    CloseSwitcher,
    /// A click on a page tab of the click-mode switcher canvas.
    SwitcherPage {
        page: u8,
    },
    /// An interactive clipboard action inside a `RowKind::Clipboard` section.
    SwitcherClipboard(openlogi_ipc::SwitcherClipboardAction),
    /// An interactive workspace or display-placement action from the App Switcher.
    SwitcherWorkspace(openlogi_ipc::SwitcherWorkspaceAction),
    /// Apply a [`WindowPlacement`] from the Live Arrange HUD or pointer Window Menu.
    WindowApply {
        target: openlogi_workspaces_core::wire::WindowTarget,
        placement: openlogi_core::workspaces::WindowPlacement,
    },
    /// Run Live Auto-layout on `display_uuid` from the Arrange HUD or pointer Window Menu.
    LiveAutoLayout {
        display_uuid: String,
        preset: openlogi_core::workspaces::AutoLayoutPreset,
    },
    /// Undo the last Live window change.
    LiveUndo,
    /// Dismiss any open Arrange HUD or pointer Window Menu.
    LiveDismissOverlays,
}

impl OverlayCommand {
    pub(crate) const fn is_terminal(&self) -> bool {
        matches!(self, Self::Activate { .. } | Self::Cancel { .. })
    }

    /// Whether this is an Actions Ring update, where only the newest one
    /// matters. Every other command is a separate choice of the user's: it is
    /// sent in order, never folded into another, and never cancels one.
    pub(crate) const fn is_ring(&self) -> bool {
        matches!(
            self,
            Self::Hover { .. } | Self::Activate { .. } | Self::Cancel { .. }
        )
    }
}

/// What the view holds to talk to the agent.
pub(crate) struct Handle {
    /// The Snap-on-Drag HUD the agent says should be showing, each time that changes.
    pub(crate) snap_overlays: mpsc::UnboundedReceiver<SnapOverlayObservation>,
    /// The ring the agent says should be showing, each time that changes.
    /// `None` is no ring — including a dismissal, which is why there is no
    /// separate "close" message to recognise.
    pub(crate) invocations: mpsc::UnboundedReceiver<Option<ActionRingInvocation>>,
    /// Transient keyboard-backlight indicator state.
    pub(crate) backlights: mpsc::UnboundedReceiver<BacklightObservation>,
    /// The notices the agent says should be showing, each time that changes.
    /// An empty list is no notice, which is also how the last one ends.
    pub(crate) notices: mpsc::UnboundedReceiver<NoticeObservation>,
    /// The lock-key change the agent says should be showing, each time that
    /// changes. `None` is no indicator, which is also how one ends.
    pub(crate) lock_keys: mpsc::UnboundedReceiver<LockKeyObservation>,
    /// The clipboard panel the agent says should be showing, each time that
    /// changes.
    pub(crate) clipboards: mpsc::UnboundedReceiver<ClipboardObservation>,
    /// What the clipboard panel asks of the agent.
    pub(crate) clipboard_requests: mpsc::UnboundedSender<clipboard::Request>,
    /// What the agent answers it.
    pub(crate) clipboard_replies: mpsc::UnboundedReceiver<clipboard::Reply>,
    /// Where the view reports hover, activation, and cancellation.
    pub(crate) commands: mpsc::UnboundedSender<OverlayCommand>,
}

/// Spawn the IPC client thread. Returns immediately; the thread connects (and
/// reconnects) on its own.
pub(crate) fn spawn() -> Handle {
    let (invocation_tx, invocations) = mpsc::unbounded_channel();
    let (backlight_tx, backlights) = mpsc::unbounded_channel();
    let (notice_tx, notices) = mpsc::unbounded_channel();
    let (lock_key_tx, lock_keys) = mpsc::unbounded_channel();
    let (clipboard_tx, clipboards) = mpsc::unbounded_channel();
    let (snap_overlay_tx, snap_overlays) = mpsc::unbounded_channel();
    let (clipboard_requests, mut request_rx) = mpsc::unbounded_channel();
    let (reply_tx, clipboard_replies) = mpsc::unbounded_channel();
    let (commands, mut command_rx) = mpsc::unbounded_channel();
    let started = openlogi_core::worker::spawn("openlogi-overlay-ipc", move |runtime| {
        runtime.block_on(async {
            tokio::join!(
                observe(connect, RING, |ring| invocation_tx
                    .send(ring.invocation)
                    .is_ok()),
                observe(connect, BACKLIGHT, |observed| backlight_tx
                    .send(observed)
                    .is_ok()),
                observe(connect, NOTICES, |observed| notice_tx
                    .send(observed)
                    .is_ok()),
                observe(connect, LOCK_KEYS, |observed| lock_key_tx
                    .send(observed)
                    .is_ok()),
                observe(connect, CLIPBOARD, |observed| clipboard_tx
                    .send(observed)
                    .is_ok()),
                observe(connect, SNAP_OVERLAY, |observed| snap_overlay_tx
                    .send(observed)
                    .is_ok()),
                serve_clipboard(&mut request_rx, &reply_tx),
                send_commands(&mut command_rx)
            );
        });
    });
    if let Err(error) = started {
        warn!(%error, "overlay IPC client thread could not start");
    }
    Handle {
        snap_overlays,
        invocations,
        backlights,
        notices,
        lock_keys,
        clipboards,
        clipboard_requests,
        clipboard_replies,
        commands,
    }
}

/// One of the agent's observed cells, as the overlay follows it.
struct Cell<T: Stamped> {
    /// Start observing it over a fresh connection.
    open: fn(AgentClient) -> Observer<T>,
    /// What to call it in the log.
    what: &'static str,
    /// What to show once the agent is gone, for a cell whose agent also ends
    /// what it shows: the agent's timer went with it, so nothing else would
    /// ever end what is on screen.
    lost: Option<fn() -> T>,
}

/// The Actions Ring. It needs no `lost` value: the overlay owns how long a
/// ring shows ([`DISPLAY_LIFETIME`]).
const RING: Cell<RingObservation> = Cell {
    open: Observer::action_ring,
    what: "Actions Ring state",
    lost: None,
};

/// The keyboard-backlight indicator, which the agent hides when its time is
/// up.
const BACKLIGHT: Cell<BacklightObservation> = Cell {
    open: Observer::backlight,
    what: "backlight",
    lost: Some(backlight_lost),
};

/// The notices, which the agent ends when their time is up.
const NOTICES: Cell<NoticeObservation> = Cell {
    open: Observer::notices,
    what: "notice",
    lost: Some(no_notices),
};

/// The lock-key indicator, which the agent hides when its time is up.
const LOCK_KEYS: Cell<LockKeyObservation> = Cell {
    open: Observer::lock_keys,
    what: "lock-key",
    lost: Some(no_lock_key),
};

/// The clipboard panel. It closes with its agent, which alone can answer it.
const CLIPBOARD: Cell<ClipboardObservation> = Cell {
    open: Observer::clipboard,
    what: "clipboard",
    lost: Some(no_clipboard),
};

/// The Snap-on-Drag HUD. The agent's gesture ends it, but an agent that is
/// gone takes its gesture with it, so the HUD closes with it.
const SNAP_OVERLAY: Cell<SnapOverlayObservation> = Cell {
    open: Observer::snap_overlay,
    what: "snap overlay",
    lost: Some(no_snap_overlay),
};

/// The observation that hides the Snap HUD of an agent that is gone.
const fn no_snap_overlay() -> SnapOverlayObservation {
    SnapOverlayObservation {
        generation: 0,
        overlay: None,
        arrange_hud: None,
        window_menu: None,
    }
}

/// The observation that closes the clipboard panel of an agent that is gone.
const fn no_clipboard() -> ClipboardObservation {
    ClipboardObservation {
        generation: 0,
        panel: None,
        language: None,
    }
}

/// Carry the clipboard panel's requests to the agent, in order, until the
/// panel's side is gone. A request that fails is tried once more on a fresh
/// connection, and then dropped: the panel closes with a lost agent.
async fn serve_clipboard(
    requests: &mut mpsc::UnboundedReceiver<clipboard::Request>,
    replies: &mpsc::UnboundedSender<clipboard::Reply>,
) {
    let mut client = None;
    while let Some(mut request) = requests.recv().await {
        // Typing outruns a slow search: only the newest query matters.
        while matches!(request, clipboard::Request::Search { .. })
            && let Ok(next) = requests.try_recv()
        {
            if !matches!(next, clipboard::Request::Search { .. }) {
                // Ask for what was typed before doing what came after it.
                let _ = answer_clipboard(&mut client, request, replies).await;
            }
            request = next;
        }
        if answer_clipboard(&mut client, request.clone(), replies)
            .await
            .is_none()
        {
            client = None;
            let _ = answer_clipboard(&mut client, request, replies).await;
        }
    }
}

async fn answer_clipboard(
    client: &mut Option<AgentClient>,
    request: clipboard::Request,
    replies: &mpsc::UnboundedSender<clipboard::Reply>,
) -> Option<()> {
    use clipboard::{Reply, Request};

    if client.is_none() {
        *client = connect().await;
    }
    let client = client.as_ref()?;
    let ctx = context::current();
    match request {
        Request::Search { turn, query } => {
            let page = client
                .clipboard_search(ctx, query, None, 0, 999)
                .await
                .ok()?;
            let _ = replies.send(Reply::Page { turn, page });
        }
        Request::Preview(id) => {
            if let Some(data) = client.clipboard_preview(ctx, id).await.ok()? {
                let _ = replies.send(Reply::Preview(Box::new(data)));
            }
        }
        Request::Choose { id, plain } => {
            if let Err(error) = client.clipboard_choose(ctx, id, plain).await.ok()? {
                warn!(%error, "clipboard item not copied");
            }
        }
        Request::Paste { id, plain } => {
            if let Err(error) = client.clipboard_paste(ctx, id, plain).await.ok()? {
                warn!(%error, "clipboard item not pasted");
            }
        }
        Request::TogglePin(id) => {
            client.clipboard_pin(ctx, id, None).await.ok()?;
        }
        Request::Rename { id, title } => {
            client.clipboard_rename(ctx, id, title).await.ok()?;
        }
        Request::Delete(id) => {
            client.clipboard_delete(ctx, id).await.ok()?;
        }
        Request::IgnoreApp(id) => {
            client.clipboard_ignore_app_of(ctx, id).await.ok()?;
        }
        Request::Clear(scope) => {
            client.clipboard_clear(ctx, scope).await.ok()?;
        }
        Request::Close(origin) => client.clipboard_close(ctx, origin).await.ok()?,
    }
    Some(())
}

/// The observation that closes the indicator when the agent that was driving
/// it is gone. The generation is meaningless to the window, which only reads
/// `visible`.
const fn backlight_lost() -> BacklightObservation {
    BacklightObservation {
        generation: 0,
        current_level: 0,
        levels: 0,
        visible: false,
    }
}

/// The observation that clears the notices of an agent that is gone. The
/// window reads only the list.
const fn no_notices() -> NoticeObservation {
    NoticeObservation {
        generation: 0,
        notices: Vec::new(),
        language: None,
    }
}

/// The observation that closes the lock-key indicator of an agent that is
/// gone. The window reads only `shown`.
const fn no_lock_key() -> LockKeyObservation {
    LockKeyObservation {
        generation: 0,
        shown: None,
        language: None,
    }
}

async fn connect() -> Option<AgentClient> {
    // Declaring as an overlay is part of the handshake: an overlay
    // reconnecting on its own is an orphan of a previous run and must not wake
    // a dormant agent — an armed agent spawns its own overlay.
    let client = match client::connect_as(ClientKind::Overlay).await {
        Ok(client) => client,
        // A mismatch in either direction is not transient — this binary is
        // from a superseded install, and the agent will start the overlay
        // that matches it as soon as this one releases the role.
        Err(ConnectError::Skew(skew)) => stand_down(&skew.to_string()),
        Err(_) => return None,
    };
    let identity = client.identity(context::current()).await.ok()?;
    if let Standing::Superseded(because) = allegiance().observe(identity) {
        stand_down(&because.to_string());
    }
    Some(client)
}

/// Exit, releasing the overlay role.
///
/// Staying alive is worse than useless in every case that reaches here. A
/// superseded helper cannot serve a ring it can no longer be asked about, and
/// its claim on the role is exactly what stops the agent's supervisor from
/// starting the one that can; an orphaned helper has no agent to serve at all.
#[expect(
    clippy::exit,
    reason = "the IPC tasks run off the GPUI main thread and cannot return a status to `main`, which is parked in the application run loop; releasing the role by exiting is the point"
)]
pub(crate) fn stand_down(because: &str) -> ! {
    info!("{because} — exiting and releasing the Actions Ring overlay role");
    std::process::exit(0)
}

/// How long to keep reaching for an agent before giving up and exiting.
///
/// Nothing else bounds this process's life. The agent starts it detached and
/// never kills it — the menu-bar Quit is a `process::exit`, which runs no
/// destructors — and every other exit path here needs a *replacement* agent to
/// answer. So an agent that stops for good leaves its helper reconnecting
/// forever; one was found still at it three days on. Giving up costs almost
/// nothing: the helper only exists to keep process-start latency off the first
/// ring press, which is worth exactly zero while no agent is running, and the
/// supervisor starts a fresh one within its restart backoff once an agent is
/// back.
const GIVE_UP_AFTER: Duration = Duration::from_mins(1);

/// How long to wait between attempts to reach an agent.
const RETRY_PERIOD: Duration = Duration::from_secs(1);
/// How long the agent may take over one App Switcher workspace action.
const WORKSPACE_ACTION_DEADLINE: Duration = Duration::from_secs(30);

/// How long to wait after a connection is lost before opening the next.
const RECONNECT_PAUSE: Duration = Duration::from_millis(250);

/// The connection that carries one observed cell: its phase, and the state
/// meaningful within each phase.
///
/// A successful connection owns its [`Observer`], and with it the generation
/// cursor; a reconnect episode owns its give-up clock. Transitioning between
/// them resets the fact from the previous phase by construction.
enum ObservationLink<T: Stamped> {
    Reconnecting { unreachable_since: Option<Instant> },
    Observing(Observer<T>),
}

impl<T: Stamped> Default for ObservationLink<T> {
    fn default() -> Self {
        Self::Reconnecting {
            unreachable_since: None,
        }
    }
}

impl<T: Stamped> ObservationLink<T> {
    fn connected(&mut self, observer: Observer<T>) {
        *self = Self::Observing(observer);
    }

    fn connect_failed(&mut self, now: Instant) -> bool {
        let Self::Reconnecting { unreachable_since } = self else {
            return false;
        };
        let armed = *unreachable_since.get_or_insert(now);
        now.duration_since(armed) >= GIVE_UP_AFTER
    }

    fn disconnected(&mut self) {
        *self = Self::Reconnecting {
            unreachable_since: None,
        };
    }
}

/// Follow one of the agent's observed cells for as long as this process runs,
/// handing each new value to `deliver` until it reports that nobody is
/// listening any more. A lost connection hands over the cell's `lost` value
/// first, if it has one.
///
/// Every cell runs one of these. Each keeps its own connection and give-up
/// clock, so they reach the same verdict about an agent that has gone, and a
/// failure on one does not interrupt the others. `connect` is [`connect`] in
/// production.
async fn observe<T: Stamped, C: Future<Output = Option<AgentClient>>>(
    mut connect: impl FnMut() -> C,
    cell: Cell<T>,
    mut deliver: impl FnMut(T) -> bool,
) {
    let mut link = ObservationLink::<T>::default();
    loop {
        if matches!(&link, ObservationLink::Reconnecting { .. }) {
            if let Some(client) = connect().await {
                // Generation 0 says "I have seen nothing", so the first
                // answer is whatever is showing right now. A replacement
                // agent numbers its own generations, so every connection
                // starts there independently.
                link.connected((cell.open)(client));
            } else {
                if link.connect_failed(Instant::now()) {
                    stand_down(&format!("no agent has answered for {GIVE_UP_AFTER:?}"));
                }
                tokio::time::sleep(RETRY_PERIOD).await;
                continue;
            }
        }
        let ObservationLink::Observing(observer) = &mut link else {
            continue;
        };
        match observer.next().await {
            // The hold elapsing with nothing new, or a stale reply: still
            // alive, nothing to show.
            Ok(None) => {}
            Ok(Some(latest)) => {
                if !deliver(latest) {
                    return;
                }
            }
            Err(error) => {
                debug!(?error, "{} channel disconnected", cell.what);
                link.disconnected();
                if let Some(lost) = cell.lost
                    && !deliver(lost())
                {
                    return;
                }
                // An answer that cannot be read fails again at once, so never
                // reconnect in a tight loop.
                tokio::time::sleep(RECONNECT_PAUSE).await;
            }
        }
    }
}

/// Fold a newly-produced command into the one still waiting to be sent.
///
/// A hover is dropped once its own session has already been activated or
/// cancelled — the buzz would be for a ring that is closing. It must be the
/// *same* session though: rings open back to back, and the view only emits a
/// hover when the hovered slot changes, so swallowing the new ring's first
/// hover loses it for as long as the pointer stays where it is.
fn coalesce_command(current: OverlayCommand, next: OverlayCommand) -> OverlayCommand {
    match (&next, &current) {
        (
            OverlayCommand::Hover { session_id, .. },
            OverlayCommand::Activate {
                session_id: closing,
                ..
            }
            | OverlayCommand::Cancel {
                session_id: closing,
            },
        ) if session_id == closing => current,
        _ => next,
    }
}

type CommandFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

async fn send_command(client: &AgentClient, command: OverlayCommand) -> bool {
    let ctx = context::current();
    match command {
        OverlayCommand::Hover {
            session_id,
            slot: Some(slot),
        } => client
            .action_ring_hover(ctx, session_id, slot)
            .await
            .is_ok(),
        OverlayCommand::Hover {
            session_id,
            slot: None,
        } => client.action_ring_unhover(ctx, session_id).await.is_ok(),
        OverlayCommand::Activate { session_id, slot } => client
            .action_ring_activate(ctx, session_id, slot)
            .await
            .is_ok(),
        OverlayCommand::Cancel { session_id } => {
            client.action_ring_cancel(ctx, session_id).await.is_ok()
        }
        OverlayCommand::PickSwitcherTile { row, slot } => {
            client.switcher_pick(ctx, row, slot).await.is_ok()
        }
        OverlayCommand::CloseSwitcher => client.switcher_close(ctx).await.is_ok(),
        OverlayCommand::SwitcherPage { page } => client.switcher_page(ctx, page).await.is_ok(),
        OverlayCommand::SwitcherClipboard(action) => {
            client.switcher_clipboard_action(ctx, action).await.is_ok()
        }
        OverlayCommand::SwitcherWorkspace(action) => {
            // Opening an app that is not running waits for its first window,
            // which an editor can take most of the default 10 s to show.
            let mut ctx = ctx;
            ctx.deadline = Instant::now() + WORKSPACE_ACTION_DEADLINE;
            client.switcher_workspace_action(ctx, action).await.is_ok()
        }
        OverlayCommand::WindowApply { target, placement } => client
            .workspace_window_apply(ctx, target, placement)
            .await
            .is_ok(),
        OverlayCommand::LiveAutoLayout {
            display_uuid,
            preset,
        } => client
            .workspace_live_auto_layout(ctx, display_uuid, preset)
            .await
            .is_ok(),
        OverlayCommand::LiveUndo => client.workspace_live_undo(ctx).await.is_ok(),
        OverlayCommand::LiveDismissOverlays => {
            client.workspace_live_dismiss_overlays(ctx).await.is_ok()
        }
    }
}

async fn send_commands(rx: &mut mpsc::UnboundedReceiver<OverlayCommand>) {
    send_commands_with(
        rx,
        || Box::pin(connect()),
        |client, command| Box::pin(send_command(client, command)),
    )
    .await;
}

async fn send_commands_with<C>(
    rx: &mut mpsc::UnboundedReceiver<OverlayCommand>,
    mut connect_client: impl FnMut() -> CommandFuture<'static, Option<C>>,
    mut send: impl for<'a> FnMut(&'a C, OverlayCommand) -> CommandFuture<'a, bool>,
) {
    let mut client = None;
    let mut backlog = VecDeque::new();
    loop {
        let mut command = match backlog.pop_front() {
            Some(command) => command,
            None => match rx.recv().await {
                Some(command) => command,
                None => return,
            },
        };
        let mut deadline = command_deadline(&command);
        loop {
            while let Ok(next) = rx.try_recv() {
                (command, deadline) = absorb(&command, deadline, &mut backlog, next);
            }
            if client.is_none() {
                match await_command_attempt(
                    rx,
                    &mut backlog,
                    command.clone(),
                    deadline,
                    connect_client(),
                )
                .await
                {
                    CommandAttempt::Completed(connected) => client = connected,
                    CommandAttempt::Superseded(next, next_deadline) => {
                        command = next;
                        deadline = next_deadline;
                        continue;
                    }
                    CommandAttempt::Expired => break,
                    CommandAttempt::Closed => return,
                }
            }
            let Some(active) = client.as_ref() else {
                let Some((next, next_deadline)) =
                    wait_for_retry(rx, &mut backlog, command.clone(), deadline).await
                else {
                    break;
                };
                command = next;
                deadline = next_deadline;
                continue;
            };
            match await_command_attempt(
                rx,
                &mut backlog,
                command.clone(),
                deadline,
                send(active, command.clone()),
            )
            .await
            {
                CommandAttempt::Completed(false) => client = None,
                CommandAttempt::Superseded(next, next_deadline) => {
                    command = next;
                    deadline = next_deadline;
                    continue;
                }
                CommandAttempt::Completed(true) | CommandAttempt::Expired => break,
                CommandAttempt::Closed => return,
            }
            let Some((next, next_deadline)) =
                wait_for_retry(rx, &mut backlog, command.clone(), deadline).await
            else {
                break;
            };
            command = next;
            deadline = next_deadline;
        }
    }
}

#[derive(Debug)]
enum CommandAttempt<T> {
    Completed(T),
    Superseded(OverlayCommand, Option<Instant>),
    Expired,
    Closed,
}

async fn await_command_attempt<T>(
    rx: &mut mpsc::UnboundedReceiver<OverlayCommand>,
    backlog: &mut VecDeque<OverlayCommand>,
    command: OverlayCommand,
    deadline: Option<Instant>,
    attempt: impl Future<Output = T>,
) -> CommandAttempt<T> {
    tokio::pin!(attempt);
    loop {
        tokio::select! {
            result = &mut attempt => return CommandAttempt::Completed(result),
            next = rx.recv() => {
                let Some(next) = next else {
                    return CommandAttempt::Closed;
                };
                let mut pending = absorb(&command, deadline, backlog, next);
                while let Ok(next) = rx.try_recv() {
                    pending = absorb(&pending.0, pending.1, backlog, next);
                }
                if pending.0 != command {
                    return CommandAttempt::Superseded(pending.0, pending.1);
                }
            }
            () = deadline_elapsed(deadline) => return CommandAttempt::Expired,
        }
    }
}

async fn deadline_elapsed(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        tokio::time::sleep_until(deadline.into()).await;
    } else {
        std::future::pending::<()>().await;
    }
}

fn command_deadline(command: &OverlayCommand) -> Option<Instant> {
    command
        .is_terminal()
        .then(|| Instant::now() + DISPLAY_LIFETIME)
}

fn merge_pending(
    command: &OverlayCommand,
    deadline: Option<Instant>,
    next: OverlayCommand,
) -> (OverlayCommand, Option<Instant>) {
    let pending = coalesce_command(command.clone(), next);
    let deadline = if pending == *command {
        deadline
    } else {
        command_deadline(&pending)
    };
    (pending, deadline)
}

/// Take `next` in while `command` waits or is in flight: a ring update folds
/// into a ring command; anything else queues behind it in `backlog`.
fn absorb(
    command: &OverlayCommand,
    deadline: Option<Instant>,
    backlog: &mut VecDeque<OverlayCommand>,
    next: OverlayCommand,
) -> (OverlayCommand, Option<Instant>) {
    if command.is_ring() && next.is_ring() && backlog.is_empty() {
        return merge_pending(command, deadline, next);
    }
    match backlog.back_mut() {
        Some(last) if last.is_ring() && next.is_ring() => {
            *last = coalesce_command(last.clone(), next);
        }
        _ => backlog.push_back(next),
    }
    (command.clone(), deadline)
}

async fn wait_for_retry(
    rx: &mut mpsc::UnboundedReceiver<OverlayCommand>,
    backlog: &mut VecDeque<OverlayCommand>,
    command: OverlayCommand,
    deadline: Option<Instant>,
) -> Option<(OverlayCommand, Option<Instant>)> {
    if !retry_before(deadline) {
        return None;
    }
    tokio::select! {
        () = tokio::time::sleep(Duration::from_millis(100)) => Some((command, deadline)),
        next = rx.recv() => {
            let mut pending = absorb(&command, deadline, backlog, next?);
            while let Ok(next) = rx.try_recv() {
                pending = absorb(&pending.0, pending.1, backlog, next);
            }
            Some(pending)
        }
    }
}

fn retry_before(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|deadline| Instant::now() < deadline)
}

#[cfg(test)]
mod tests;
