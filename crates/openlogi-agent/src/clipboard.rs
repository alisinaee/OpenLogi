//! The agent binary's side of the clipboard history: settings and the global
//! hotkey applied to the manager, the panel opened over the app in front, and
//! the IPC answers.
//!
//! The manager may wait on the Keychain or the disk, so nothing here calls it
//! on an async worker or on the main thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use openlogi_agent_core::clipboard::ClipboardManager;
use openlogi_agent_core::observable::ObservableState;
use openlogi_core::clipboard::{ClipId, ClipboardError, PasteOutcome};
use openlogi_core::config::{ClipboardSettings, Config, ConfigEdit, ConfigError};
use openlogi_ipc::{ClipboardObservation, Generation, NoticeKind, OBSERVE_HOLD};
use tracing::warn;

/// How often a save that lost a race with another writer is tried again.
const SAVE_RETRIES: u32 = 3;

/// The newest [`apply`]: each runs on its own thread, so only this one may take
/// effect.
static NEWEST: AtomicU64 = AtomicU64::new(0);

/// Run `work` on the manager without blocking an async worker. `None` when the
/// worker thread panicked.
pub(crate) async fn blocking<R: Send + 'static>(
    observable: &Arc<ObservableState>,
    work: impl FnOnce(&ClipboardManager) -> R + Send + 'static,
) -> Option<R> {
    let manager = observable.clipboard().clone();
    tokio::task::spawn_blocking(move || work(&manager))
        .await
        .inspect_err(|error| warn!(%error, "clipboard request failed"))
        .ok()
}

/// Run `work` on the manager from a thread that must not wait for it.
pub(crate) fn detached(
    observable: &Arc<ObservableState>,
    work: impl FnOnce(&ClipboardManager) + Send + 'static,
) {
    let manager = observable.clipboard().clone();
    let started = std::thread::Builder::new()
        .name("openlogi-clipboard".into())
        .spawn(move || work(&manager));
    if let Err(error) = started {
        warn!(%error, "could not start a clipboard thread");
    }
}

/// Start, stop or update the history for `settings`, and its hotkey with it.
pub(crate) fn apply(observable: &Arc<ObservableState>, settings: ClipboardSettings) {
    let hotkey = settings.effective_hotkey().cloned();
    #[cfg(target_os = "macos")]
    crate::hotkey_macos::set(Arc::clone(observable), hotkey);
    #[cfg(not(target_os = "macos"))]
    drop(hotkey);
    let turn = NEWEST.fetch_add(1, Ordering::AcqRel) + 1;
    detached(observable, move |manager| {
        if NEWEST.load(Ordering::Acquire) == turn {
            manager.apply_settings(settings);
        }
    });
}

/// Apply the clipboard settings on disk: the agent was armed, and the file may
/// have changed while it was dormant.
pub(crate) fn apply_saved(observable: &Arc<ObservableState>) {
    match Config::load_or_default() {
        Ok(config) => apply(observable, config.app_settings.clipboard),
        Err(error) => warn!(%error, "could not read the clipboard settings"),
    }
}

/// Open the panel over the app in front, or close it.
pub(crate) fn toggle_panel(observable: &Arc<ObservableState>) {
    detached(observable, |manager| {
        let _ = manager.toggle_panel(openlogi_hook::frontmost_application());
    });
}

/// Close the panel when the app it was opened over is no longer in front.
pub(crate) fn front_app_changed(observable: &Arc<ObservableState>) {
    detached(observable, |manager| {
        manager.front_app_changed(openlogi_hook::frontmost_application().as_ref());
    });
}

/// Wait until the panel differs from generation `since`, then answer with it.
pub(crate) async fn observe(
    observable: &Arc<ObservableState>,
    since: Generation,
) -> ClipboardObservation {
    let mut revisions = observable.clipboard().subscribe();
    let changed = revisions.wait_for(|revision| *revision != since);
    let _ = tokio::time::timeout(OBSERVE_HOLD, changed).await;
    let (appearance, scale, language) = observable.read_switcher(|inputs| {
        (
            inputs.appearance.clone(),
            inputs.layout.window_scale,
            inputs.language.clone(),
        )
    });
    blocking(observable, move |manager| {
        // Read before the panel, so a change in between is observed again.
        let generation = manager.revision();
        ClipboardObservation {
            generation,
            panel: manager.build_panel_view(
                appearance,
                scale,
                false,
                openlogi_hook::cursor_position().map(rounded),
            ),
            language,
        }
    })
    .await
    .unwrap_or(ClipboardObservation {
        generation: since,
        panel: None,
        language: None,
    })
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "screen coordinates fit an i32, and the cast saturates"
)]
fn rounded(position: openlogi_hook::CursorPosition) -> (i32, i32) {
    (position.x.round() as i32, position.y.round() as i32)
}

/// Copy an item and paste it into the app the panel was opened over, and tell
/// the user when it could only be copied.
pub(crate) async fn paste(
    observable: &Arc<ObservableState>,
    id: ClipId,
    plain: Option<bool>,
) -> Result<PasteOutcome, ClipboardError> {
    let outcome = blocking(observable, move |manager| manager.paste_item(id, plain))
        .await
        .unwrap_or(Err(ClipboardError::Disabled))?;
    if let PasteOutcome::CopiedOnly(reason) = &outcome {
        let language = observable.read_switcher(|inputs| inputs.language.clone());
        observable.notices().post(
            NoticeKind::ClipboardCopiedOnly {
                reason: reason.clone(),
            },
            language,
        );
    }
    Ok(outcome)
}

/// Save "do not record copies from this app" for the app item `id` came from.
/// Answers the app's id and the settings saved, or `None` when nothing changed.
pub(crate) async fn ignore_app_of(
    observable: &Arc<ObservableState>,
    id: ClipId,
) -> Option<(String, ClipboardSettings)> {
    blocking(observable, move |manager| {
        let app = manager.source_app_of(id)?;
        match save_ignored_app(&app) {
            Ok(Some(settings)) => Some((app, settings)),
            Ok(None) => None,
            Err(error) => {
                warn!(%error, "could not save the ignored clipboard app");
                None
            }
        }
    })
    .await
    .flatten()
}

/// Stop recording copies from `app`. `None` when it is not recorded already.
fn save_ignored_app(app: &str) -> Result<Option<ClipboardSettings>, ConfigError> {
    let mut retries = 0;
    loop {
        let mut edit = ConfigEdit::load(&openlogi_core::paths::config_path()?)?;
        let settings = &mut edit.config_mut().app_settings.clipboard;
        if !settings.stop_recording(app) {
            return Ok(None);
        }
        let saved = settings.clone();
        match edit.commit() {
            Ok(_) => return Ok(Some(saved)),
            Err(ConfigError::Conflict { .. }) if retries < SAVE_RETRIES => retries += 1,
            Err(error) => return Err(error),
        }
    }
}
