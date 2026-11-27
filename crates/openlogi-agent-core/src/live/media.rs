//! The now-playing widget: the track in Spotify or Music, asked of a player
//! that already runs.

use openlogi_core::switcher_layout::{Freshness, Reading};

/// The players asked, in order.
#[cfg(target_os = "macos")]
const PLAYERS: [&str; 2] = ["com.spotify.client", "com.apple.Music"];

/// What the tile shows when nothing plays or the player cannot be asked.
fn nothing() -> Reading {
    Reading {
        primary: "\u{2014}".to_owned(),
        ..Reading::unavailable()
    }
}

/// Ask the first running player in [`PLAYERS`] to run `body`, returning its
/// output if it succeeded.
#[cfg(target_os = "macos")]
fn tell_running_player(body: &str) -> Option<String> {
    for player in PLAYERS {
        // Asking an app that is not running would start it.
        if !openlogi_inject::app_is_running(player) {
            continue;
        }
        let script = format!("tell application id \"{player}\" to {body}");
        if let Some(output) = super::script::run_limited("/usr/bin/osascript", &["-e", &script]) {
            return Some(output);
        }
    }
    None
}

/// The first running player's track, or an unavailable reading. The first run
/// makes macOS ask the user to let OpenLogi control the player; until it is
/// granted the question fails and the tile shows a dash.
#[cfg(target_os = "macos")]
pub(super) fn sample() -> Reading {
    tell_running_player(
        "return (name of current track) & \"\\n\" & (artist of current track) & \"\\n\" & (player state as text)",
    )
    .map_or_else(nothing, |output| parse_track(&output))
}

/// Off macOS there is no player to ask.
#[cfg(not(target_os = "macos"))]
pub(super) fn sample() -> Reading {
    nothing()
}

/// Toggle play/pause on the active player.
///
/// On macOS, a running player in [`PLAYERS`] is toggled directly via
/// AppleScript so remote playback (such as Spotify Connect) still responds
/// even when the app does not own the system MediaRemote session; otherwise
/// falls back to the OS media key.
pub(crate) fn toggle_play_pause() {
    #[cfg(target_os = "macos")]
    if tell_running_player("playpause").is_some() {
        return;
    }
    openlogi_inject::execute(&openlogi_core::binding::Action::PlayPause);
}

/// The reading of a player's answer: track, artist and state on three lines.
/// A paused player prefixes the artist with a pause sign.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "macOS only"))]
fn parse_track(output: &str) -> Reading {
    let mut lines = output.lines().map(str::trim);
    let track = lines.next().unwrap_or("");
    if track.is_empty() {
        return nothing();
    }
    let artist = lines.next().unwrap_or("");
    let paused = lines.next().is_some_and(|state| state == "paused");
    let secondary = if paused {
        format!("\u{23f8} {artist}")
    } else {
        artist.to_owned()
    };
    Reading {
        primary: track.chars().take(40).collect(),
        secondary: secondary.trim_end().chars().take(40).collect(),
        percent: None,
        freshness: Freshness::Fresh,
        ..Reading::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_track_reads_playing_paused_and_empty() {
        let playing = parse_track("Song\nArtist\nplaying\n");
        assert_eq!(
            (playing.primary.as_str(), playing.secondary.as_str()),
            ("Song", "Artist")
        );
        assert_eq!(playing.freshness, Freshness::Fresh);
        assert_eq!(
            parse_track("Song\nArtist\npaused").secondary,
            "\u{23f8} Artist"
        );
        assert_eq!(parse_track(""), nothing());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn off_macos_now_playing_is_unavailable() {
        assert_eq!(sample().freshness, Freshness::Unavailable);
    }
}
