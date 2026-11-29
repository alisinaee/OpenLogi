//! Pure recording analyzer converting raw captured user events into native
//! [`openlogi_core::binding::WorkflowStep`] sequences (coalescing terminal typing
//! into single shell commands).

use openlogi_core::binding::{KeyCombo, WorkflowStep};
use serde::{Deserialize, Serialize};

/// Known macOS terminal emulators whose Return-terminated typing is coalesced
/// into a single shell command step.
const TERMINAL_APPS: [&str; 7] = [
    "Terminal",
    "iTerm2",
    "Ghostty",
    "Warp",
    "Alacritty",
    "Kitty",
    "WezTerm",
];

/// Whether `app_name` is a recognized terminal emulator.
#[must_use]
pub fn is_terminal_app(app_name: &str) -> bool {
    TERMINAL_APPS
        .iter()
        .any(|t| t.eq_ignore_ascii_case(app_name.trim()))
}

/// Raw recorded interaction event emitted by `ActionRecorder`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordedEvent {
    /// Text typed while `app_name` was frontmost.
    KeyText {
        /// Frontmost application display name.
        app_name: String,
        /// Typed character(s).
        text: String,
    },
    /// Return/Enter key pressed while `app_name` was frontmost.
    ReturnKey {
        /// Frontmost application display name.
        app_name: String,
    },
    /// Recorded keyboard shortcut.
    KeyCombo(KeyCombo),
    /// Explicit pause between actions.
    WaitMs(u32),
}

/// Coalesce a stream of raw [`RecordedEvent`]s into clean native [`WorkflowStep`]s.
#[must_use]
pub fn analyze_recording(events: &[RecordedEvent]) -> Vec<WorkflowStep> {
    let mut steps = Vec::new();
    let mut pending_text = String::new();
    let mut pending_app: Option<String> = None;

    let flush_text = |text: &mut String, app: &mut Option<String>, out: &mut Vec<WorkflowStep>| {
        if !text.is_empty() {
            out.push(WorkflowStep::TypeText(std::mem::take(text)));
        }
        *app = None;
    };

    for ev in events {
        match ev {
            RecordedEvent::KeyText { app_name, text } => {
                if pending_app.as_deref() != Some(app_name.as_str()) {
                    flush_text(&mut pending_text, &mut pending_app, &mut steps);
                    pending_app = Some(app_name.clone());
                }
                pending_text.push_str(text);
            }
            RecordedEvent::ReturnKey { app_name } => {
                if is_terminal_app(app_name) && !pending_text.trim().is_empty() {
                    let cmd = std::mem::take(&mut pending_text).trim().to_owned();
                    pending_app = None;
                    steps.push(WorkflowStep::RunShellCommand(cmd));
                } else {
                    flush_text(&mut pending_text, &mut pending_app, &mut steps);
                    if let Ok(ret) = "Return".parse::<KeyCombo>() {
                        steps.push(WorkflowStep::PressKey(ret));
                    }
                }
            }
            RecordedEvent::KeyCombo(combo) => {
                flush_text(&mut pending_text, &mut pending_app, &mut steps);
                steps.push(WorkflowStep::PressKey(combo.clone()));
            }
            RecordedEvent::WaitMs(ms) => {
                flush_text(&mut pending_text, &mut pending_app, &mut steps);
                if *ms > 0 {
                    steps.push(WorkflowStep::Delay {
                        millis: u64::from(*ms),
                    });
                }
            }
        }
    }
    flush_text(&mut pending_text, &mut pending_app, &mut steps);
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_terminal_typing_into_single_shell_command() {
        let events = vec![
            RecordedEvent::KeyText {
                app_name: "Ghostty".into(),
                text: "cargo ".into(),
            },
            RecordedEvent::KeyText {
                app_name: "Ghostty".into(),
                text: "test".into(),
            },
            RecordedEvent::ReturnKey {
                app_name: "Ghostty".into(),
            },
        ];
        let steps = analyze_recording(&events);
        assert_eq!(
            steps,
            vec![WorkflowStep::RunShellCommand("cargo test".into())]
        );
    }
}
