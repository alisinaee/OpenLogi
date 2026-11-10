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

/// The first running player's track, or an unavailable reading. The first run
/// makes macOS ask the user to let OpenLogi control the player; until it is
/// granted the question fails and the tile shows a dash.
#[cfg(target_os = "macos")]
pub(super) fn sample() -> Reading {
    for player in PLAYERS {
        // Asking an app that is not running would start it.
        if !openlogi_inject::app_is_running(player) {
            continue;
        }
        let script = format!(
            "tell application id \"{player}\" to return (name of current track) & \"\\n\" & (artist of current track) & \"\\n\" & (player state as text)"
        );
        if let Some(output) = super::script::run_limited("/usr/bin/osascript", &["-e", &script]) {
            return parse_track(&output);
        }
    }
    nothing()
}

/// Off macOS there is no player to ask.
#[cfg(not(target_os = "macos"))]
pub(super) fn sample() -> Reading {
    nothing()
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
