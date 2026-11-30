//! The notices the overlay shows: when the agent posts one, and how long it
//! stays.
//!
//! The agent owns a notice's whole life. It posts the notice, and the notice
//! ends when its time is up, so an overlay that starts or reconnects shows only
//! what is still current and never a toast it missed. Nothing runs a timer:
//! the long-poll that waits for a change also waits for the next notice to end,
//! and every read and every post first drops the notices whose time is up.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use openlogi_core::binding::APP_SWITCHER_HOLD_LIMIT;
use openlogi_core::config::{AppSettings, DesktopSwitcherSize};
use openlogi_core::desktop_schema::DesktopSchema;
use openlogi_core::device::{BatteryInfo, BatteryLevel, BatteryStatus};
use openlogi_core::switcher_layout::CanvasView;
use openlogi_ipc::{
    DESKTOP_SWITCH_FADE, DESKTOP_SWITCH_HOLD, Generation, Notice, NoticeKind, NoticeObservation,
    OBSERVE_HOLD,
};
use tokio::sync::watch;
use tokio::time::Instant;

/// How long a notice shows.
pub const NOTICE_LIFETIME: Duration = Duration::from_secs(8);

/// A charge at or above which a battery that was low counts as charged again.
const RECHARGED_PERCENT: u8 = 30;

struct Posted {
    notice: Notice,
    ends: Instant,
}

/// Whether `kind` is one of the two switchers, which take the same place on
/// the board.
fn is_switcher(kind: &NoticeKind) -> bool {
    matches!(
        kind,
        NoticeKind::DesktopSwitch { .. }
            | NoticeKind::AppSwitcher { .. }
            | NoticeKind::AppCanvas { .. }
    )
}

/// What a republish does with the locale the observation carries.
enum Locale {
    /// Keep the one the last post set: an ending notice says nothing about it.
    Keep,
    /// Set the one a new post was made in (`None` follows the overlay host).
    Set(Option<String>),
}

/// The notices the overlay should be showing, and the cell it observes.
pub struct NoticeBoard {
    next_id: AtomicU64,
    posted: Mutex<Vec<Posted>>,
    published: watch::Sender<NoticeObservation>,
}

impl Default for NoticeBoard {
    fn default() -> Self {
        // Generation 1: 0 is the observer's "seen nothing" sentinel.
        let (published, _) = watch::channel(NoticeObservation {
            generation: 1,
            notices: Vec::new(),
            language: None,
        });
        Self {
            next_id: AtomicU64::new(1),
            posted: Mutex::new(Vec::new()),
            published,
        }
    }
}

/// The last desktop map a switch read. A roll posts an optimistic report per
/// step with no map, and only the highlighted desktop changes between them, so
/// each such report borrows the last map instead of flipping the switcher to
/// plain boxes; a report with a map refreshes it.
#[derive(Debug, Default)]
pub struct SchemaCarry {
    last: Mutex<Option<DesktopSchema>>,
}

impl SchemaCarry {
    /// The map to post for a report of `count` desktops that read `schema`:
    /// that map, else the last one when it still fits `count`, else none.
    pub fn carry(&self, count: u16, schema: Option<DesktopSchema>) -> Option<DesktopSchema> {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(schema) = schema {
            *last = Some(schema.clone());
            return Some(schema);
        }
        last.as_ref()
            .filter(|last| last.spaces.len() == usize::from(count))
            .cloned()
    }
}

impl NoticeBoard {
    /// Show `kind` for [`NOTICE_LIFETIME`], in the UI locale `language`
    /// (`None` follows the overlay host's system locale).
    pub fn post(&self, kind: NoticeKind, language: Option<String>) {
        self.post_for(kind, language, NOTICE_LIFETIME);
    }

    /// Show where a desktop switch left the display, replacing the switcher
    /// already on show, until its hold and fade are over. Callable from any
    /// thread: it takes a short lock and never waits.
    pub fn post_desktop_switch(
        &self,
        count: u16,
        current: u16,
        schema: Option<DesktopSchema>,
        size: DesktopSwitcherSize,
        language: Option<String>,
    ) {
        self.post_for(
            NoticeKind::DesktopSwitch {
                count,
                current,
                schema,
                size,
            },
            language,
            DESKTOP_SWITCH_HOLD + DESKTOP_SWITCH_FADE,
        );
    }

    /// Show the app switcher canvas, replacing the one on show, until
    /// [`Self::end_app_switcher`] or its lifetime expires, whichever is first.
    /// Interactive (click-mode) canvases use a long lifetime instead of the hold
    /// safety limit. Callable from any thread: it takes a short lock and never
    /// waits.
    pub fn post_app_canvas(&self, view: CanvasView, language: Option<String>) {
        let lifetime = if view.interactive {
            Duration::from_secs(3600)
        } else {
            APP_SWITCHER_HOLD_LIMIT
        };
        self.post_for(NoticeKind::AppCanvas { view }, language, lifetime);
    }

    /// Remove the app switcher from the board: its press ended.
    pub fn end_app_switcher(&self) {
        let mut posted = self.posted();
        let before = posted.len();
        posted.retain(|posted| {
            !matches!(
                posted.notice.kind,
                NoticeKind::AppSwitcher { .. } | NoticeKind::AppCanvas { .. }
            )
        });
        if posted.len() != before {
            self.publish(&posted, Locale::Keep);
        }
    }

    fn post_for(&self, kind: NoticeKind, language: Option<String>, lifetime: Duration) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        let mut posted = self.posted();
        // No overlay may be observing to end them, so a post drops what has
        // ended too: the list never grows past the notices still current.
        // Of the switchers only the latest shows, so it drops the older one.
        let switcher = is_switcher(&kind);
        posted
            .retain(|posted| posted.ends > now && !(switcher && is_switcher(&posted.notice.kind)));
        posted.push(Posted {
            notice: Notice { id, kind },
            ends: now + lifetime,
        });
        self.publish(&posted, Locale::Set(language));
    }

    /// Serve one [`Agent::observe_notices`](openlogi_ipc::Agent::observe_notices):
    /// answer once the notices differ from generation `since`, including when
    /// one ends, or with the unchanged notices after [`OBSERVE_HOLD`].
    pub async fn observe(&self, since: Generation) -> NoticeObservation {
        let hold_ends = Instant::now() + OBSERVE_HOLD;
        let mut rx = self.published.subscribe();
        loop {
            let now = Instant::now();
            let next_end = self.end_due(now);
            {
                let observed = rx.borrow_and_update();
                if observed.generation != since || now >= hold_ends {
                    return observed.clone();
                }
            }
            let wake = next_end.map_or(hold_ends, |end| end.min(hold_ends));
            // A change, a notice's end, or the end of the hold: look again.
            // The sender lives as long as `self`, so `changed` cannot fail.
            let _ = tokio::time::timeout_at(wake, rx.changed()).await;
        }
    }

    /// Drop the notices whose time is up at `now`, and say when the next of
    /// the rest ends.
    fn end_due(&self, now: Instant) -> Option<Instant> {
        let mut posted = self.posted();
        let before = posted.len();
        posted.retain(|posted| posted.ends > now);
        if posted.len() != before {
            self.publish(&posted, Locale::Keep);
        }
        posted.iter().map(|posted| posted.ends).min()
    }

    /// Republish the notices with the `locale` given.
    ///
    /// Every caller changes the list: a post adds a notice with a new id, and
    /// an end republishes only when a notice has gone.
    fn publish(&self, posted: &[Posted], locale: Locale) {
        let notices: Vec<Notice> = posted.iter().map(|posted| posted.notice.clone()).collect();
        self.published.send_modify(|observed| {
            if let Locale::Set(language) = locale {
                observed.language = language;
            }
            observed.notices = notices;
            observed.generation += 1;
        });
    }

    fn posted(&self) -> MutexGuard<'_, Vec<Posted>> {
        // A panic mid-update leaves at worst a notice that ends late.
        self.posted.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Which devices have had their low battery announced.
///
/// A device is announced once per discharge: when its battery first needs
/// attention ([`BatteryInfo::needs_attention`]), and again only after it has
/// been charged. A reading that wobbles around the threshold is not a new
/// discharge.
///
/// While the user has the notices off, [`Self::take_reading`] still takes in
/// every reading, so a recharge in that time still ends the device's
/// discharge.
#[derive(Debug, Default)]
pub struct LowBatteryWatch {
    announced: HashSet<String>,
}

impl LowBatteryWatch {
    /// Take in `device`'s latest reading under the user's
    /// [`AppSettings::low_battery_notifications`] choice. Answers whether to
    /// announce its low battery now.
    ///
    /// While the notices are off, the reading is still taken in, muted: a
    /// recharge in that time ends the device's discharge, and a battery that
    /// ran low meanwhile is announced on the first reading after they are
    /// turned on.
    ///
    /// An offline device reports only its last known battery, which says
    /// nothing new, so callers pass the readings of online devices only.
    pub fn take_reading(
        &mut self,
        settings: &AppSettings,
        device: &str,
        battery: &BatteryInfo,
    ) -> bool {
        if settings.low_battery_notifications {
            return self.observe(device, battery);
        }
        self.observe_muted(device, battery);
        false
    }

    /// Take in `device`'s latest reading. Answers whether to announce its low
    /// battery now.
    fn observe(&mut self, device: &str, battery: &BatteryInfo) -> bool {
        if battery.needs_attention() {
            return self.announced.insert(device.to_owned());
        }
        self.observe_muted(device, battery);
        false
    }

    /// Take in `device`'s latest reading while the user has the notices off.
    /// A recharge still ends its discharge. A low reading is not marked as
    /// announced, so the first low reading after the notices are back on
    /// announces it. A reading that needs attention is never a recharge.
    fn observe_muted(&mut self, device: &str, battery: &BatteryInfo) {
        if recharged(battery) {
            self.announced.remove(device);
        }
    }
}

/// Whether a battery has been charged since it was low: it is charging now,
/// it reads [`RECHARGED_PERCENT`] or more, or, without a percentage, its level
/// is good or full again.
fn recharged(battery: &BatteryInfo) -> bool {
    let charging = matches!(
        battery.status,
        BatteryStatus::Charging | BatteryStatus::ChargingSlow | BatteryStatus::Full
    );
    charging
        || battery.percentage.map_or_else(
            || matches!(battery.level, BatteryLevel::Good | BatteryLevel::Full),
            |charge| charge >= RECHARGED_PERCENT,
        )
}

#[cfg(test)]
mod tests;
