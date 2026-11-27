//! The control widgets: keep awake and volume.

use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};

use openlogi_core::switcher_layout::Reading;

use super::script::run_limited;
use super::system::fresh;

/// The `caffeinate` this agent started, while it runs.
static AWAKE: Mutex<Option<Child>> = Mutex::new(None);

pub(super) fn keep_awake_reading() -> Reading {
    if !cfg!(target_os = "macos") {
        return Reading::unavailable();
    }
    let mut awake = AWAKE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(child) = awake.as_mut()
        && !matches!(child.try_wait(), Ok(None))
    {
        *awake = None;
    }
    fresh(
        if awake.is_some() { "On" } else { "Off" }.to_owned(),
        String::new(),
        None,
    )
}

/// Start keeping the computer awake, or stop. It also stops with the agent.
pub(crate) fn toggle_keep_awake() {
    let mut awake = AWAKE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(mut child) = awake.take() {
        let _ = child.kill();
        let _ = child.wait();
        return;
    }
    let pid = std::process::id().to_string();
    match Command::new("/usr/bin/caffeinate")
        .args(["-di", "-w", &pid])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => *awake = Some(child),
        Err(error) => tracing::warn!(%error, "could not keep the computer awake"),
    }
}

/// `"42 false"`: the level and whether it is muted.
fn parse_volume(output: &str) -> Option<(u8, bool)> {
    let mut fields = output.split_whitespace();
    let level: u8 = fields.next()?.parse().ok()?;
    Some((level.min(100), fields.next()? == "true"))
}

fn current_volume() -> Option<(u8, bool)> {
    let output = run_limited(
        "/usr/bin/osascript",
        &[
            "-e",
            "set v to get volume settings",
            "-e",
            "(output volume of v as text) & \" \" & (output muted of v as text)",
        ],
    )?;
    parse_volume(&output)
}

/// The volume. A device whose volume macOS does not control has none.
pub(super) fn volume() -> Reading {
    match current_volume().filter(|_| cfg!(target_os = "macos")) {
        Some((level, muted)) => fresh(
            format!("{level}%"),
            if muted {
                "Muted".to_owned()
            } else {
                String::new()
            },
            Some(if muted { 0 } else { level }),
        ),
        None => Reading::unavailable(),
    }
}

/// Mute the sound, or unmute it.
pub(crate) fn toggle_mute() {
    let Some((_, muted)) = current_volume() else {
        return;
    };
    let command = format!("set volume output muted {}", !muted);
    if run_limited("/usr/bin/osascript", &["-e", &command]).is_none() {
        tracing::warn!("could not change the volume");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_answers_are_parsed() {
        assert_eq!(parse_volume("42 false\n"), Some((42, false)));
        assert_eq!(parse_volume("7 true"), Some((7, true)));
        assert_eq!(parse_volume("missing value false"), None);
    }
}
