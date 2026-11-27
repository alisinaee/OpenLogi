//! Foreground observation through wlroots foreign-toplevel management.

use std::collections::HashMap;
use std::io;
use std::os::fd::AsRawFd as _;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use wayland_client::backend::ObjectId;
use wayland_client::protocol::wl_callback;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy as _, QueueHandle, event_created_child,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    self, ZwlrForeignToplevelHandleV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    self, ZwlrForeignToplevelManagerV1,
};

use super::ForegroundSource;
use crate::{ApplicationIdentity, ForegroundApplication, IdentityKind};

const MANAGER_MAX_VERSION: u32 = 3;
const INITIALIZATION_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_TIMEOUT: Duration = Duration::from_millis(25);

#[derive(Default)]
struct Toplevel {
    app_id: Option<String>,
    activated: bool,
    pending_app_id: Option<String>,
    pending_activated: Option<bool>,
}

#[derive(Default)]
struct State {
    manager: Option<ZwlrForeignToplevelManagerV1>,
    toplevels: HashMap<ObjectId, Toplevel>,
    finished: bool,
    sync_done: bool,
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
            && interface == ZwlrForeignToplevelManagerV1::interface().name
        {
            state.manager = Some(registry.bind::<ZwlrForeignToplevelManagerV1, (), Self>(
                name,
                version.min(MANAGER_MAX_VERSION),
                queue,
                (),
            ));
        }
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } => {
                state.toplevels.insert(toplevel.id(), Toplevel::default());
            }
            zwlr_foreign_toplevel_manager_v1::Event::Finished => {
                state.finished = true;
                state.manager = None;
            }
            _ => {}
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;

        let id = handle.id();
        match event {
            Event::AppId { app_id } => {
                if let Some(toplevel) = state.toplevels.get_mut(&id) {
                    toplevel.pending_app_id = Some(app_id);
                }
            }
            Event::State { state: values } => {
                if let Some(toplevel) = state.toplevels.get_mut(&id) {
                    toplevel.pending_activated = Some(is_activated(&values));
                }
            }
            Event::Done => {
                if let Some(toplevel) = state.toplevels.get_mut(&id) {
                    if let Some(app_id) = toplevel.pending_app_id.take() {
                        toplevel.app_id = Some(app_id);
                    }
                    if let Some(activated) = toplevel.pending_activated.take() {
                        toplevel.activated = activated;
                    }
                }
            }
            Event::Closed => {
                state.toplevels.remove(&id);
                handle.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.sync_done = true;
        }
    }
}

fn is_activated(values: &[u8]) -> bool {
    use zwlr_foreign_toplevel_handle_v1::State as ToplevelState;

    let (values, _) = values.as_chunks::<4>();
    values.iter().any(|value| {
        ToplevelState::try_from(u32::from_ne_bytes(*value))
            .is_ok_and(|state| state == ToplevelState::Activated)
    })
}

fn milliseconds_until(deadline: Instant) -> i32 {
    i32::try_from(
        deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(i32::MAX as u128),
    )
    .unwrap_or(i32::MAX)
}

#[expect(
    unsafe_code,
    reason = "poll requires a pointer to the live pollfd owned by this function"
)]
fn poll_fd(fd: libc::c_int, deadline: Instant) -> bool {
    let mut descriptor = libc::pollfd {
        fd,
        events: libc::POLLIN | libc::POLLERR,
        revents: 0,
    };
    loop {
        let timeout = milliseconds_until(deadline);
        if timeout == 0 {
            return false;
        }
        // SAFETY: `descriptor` is an initialized pollfd that remains live for
        // this call, and the count accurately describes its single element.
        let result = unsafe { libc::poll(&raw mut descriptor, 1, timeout) };
        if result > 0 {
            return true;
        }
        if result == 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return false;
        }
    }
}

fn timed_roundtrip(
    connection: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    deadline: Instant,
) -> bool {
    state.sync_done = false;
    connection.display().sync(&queue.handle(), ());

    loop {
        if queue.flush().is_err() || queue.dispatch_pending(state).is_err() {
            return false;
        }
        if state.sync_done {
            return true;
        }
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        if !poll_fd(guard.connection_fd().as_raw_fd(), deadline) || guard.read().is_err() {
            return false;
        }
    }
}

fn drain_events(queue: &mut EventQueue<State>, state: &mut State) {
    if queue.flush().is_err() || queue.dispatch_pending(state).is_err() {
        state.finished = true;
        return;
    }
    let Some(guard) = queue.prepare_read() else {
        return;
    };
    if poll_fd(
        guard.connection_fd().as_raw_fd(),
        Instant::now() + POLL_TIMEOUT,
    ) && (guard.read().is_err() || queue.dispatch_pending(state).is_err())
    {
        state.finished = true;
    }
}

struct Session {
    _connection: Connection,
    queue: EventQueue<State>,
    state: State,
}

impl Session {
    fn open() -> Option<Self> {
        let connection = Connection::connect_to_env().ok()?;
        let mut queue = connection.new_event_queue();
        let registry = connection.display().get_registry(&queue.handle(), ());
        let mut state = State::default();
        let deadline = Instant::now() + INITIALIZATION_TIMEOUT;

        if !timed_roundtrip(&connection, &mut queue, &mut state, deadline)
            || state.manager.is_none()
            || !timed_roundtrip(&connection, &mut queue, &mut state, deadline)
        {
            return None;
        }
        drop(registry);
        Some(Self {
            _connection: connection,
            queue,
            state,
        })
    }
}

pub(super) struct WlrSource {
    session: Mutex<Option<Session>>,
}

impl WlrSource {
    pub(super) fn connect() -> Option<Self> {
        Session::open().map(|session| Self {
            session: Mutex::new(Some(session)),
        })
    }
}

impl ForegroundSource for WlrSource {
    fn foreground_application(&self) -> Option<ForegroundApplication> {
        let mut session = self.session.lock().ok()?;
        if session
            .as_ref()
            .is_none_or(|session| session.state.finished)
        {
            *session = Session::open();
        }

        let Session { queue, state, .. } = session.as_mut()?;
        drain_events(queue, state);
        if state.finished {
            return None;
        }
        let app_id = state
            .toplevels
            .values()
            .find(|toplevel| toplevel.activated)?
            .app_id
            .clone()?;

        Some(ForegroundApplication {
            name: None,
            identities: vec![ApplicationIdentity::new(
                IdentityKind::LinuxWaylandAppId,
                app_id,
            )],
            process_id: None,
            executable: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activated_state_is_recognized() {
        let value = u32::from(zwlr_foreign_toplevel_handle_v1::State::Activated);
        assert!(is_activated(&value.to_ne_bytes()));
    }

    #[test]
    fn elapsed_deadline_has_no_remaining_milliseconds() {
        assert_eq!(milliseconds_until(Instant::now()), 0);
    }
}
