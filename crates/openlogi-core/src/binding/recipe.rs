//! Recipes: ordinary [`Action`]s built from a few typed fields.
//!
//! A recipe adds no action type. It is the one owner of the quoting needed to
//! put user text inside an AppleScript string or a shell command line.

use super::{Action, KeyCombo, WorkflowStep};

/// How long a recipe waits for an app to come to the front before it presses
/// a key in it.
const FOCUS_DELAY_MILLIS: u64 = 350;

/// Run `command` in a new Terminal window.
#[must_use]
pub fn terminal_command(command: &str) -> Action {
    let script = format!(
        "tell application \"Terminal\"\nactivate\ndo script {}\nend tell",
        applescript_string(command)
    );
    Action::RunAppleScript(script)
}

/// Run the Apple Shortcut named `name`.
#[must_use]
pub fn apple_shortcut(name: &str) -> Action {
    Action::RunShellCommand(format!("/usr/bin/shortcuts run {}", sh_single_quoted(name)))
}

/// Bring the app `bundle_id` to the front, then press `combo` in it.
#[must_use]
pub fn shortcut_in_app(bundle_id: &str, combo: KeyCombo) -> Action {
    Action::Workflow(vec![
        WorkflowStep::RunShellCommand(format!("/usr/bin/open -b {}", sh_single_quoted(bundle_id))),
        WorkflowStep::Delay {
            millis: FOCUS_DELAY_MILLIS,
        },
        WorkflowStep::PressKey(combo),
    ])
}

/// One captured application window to reopen and position as part of a saved
/// workspace layout tile (for example three Finder windows at distinct folders).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowSnapshot {
    /// macOS bundle identifier (for example `"com.apple.finder"`).
    pub bundle_id: String,
    /// Human-readable application name (for example `"Finder"`).
    pub app_name: String,
    /// Optional POSIX directory path (used for Finder windows).
    pub path: Option<String>,
    /// Left screen coordinate in points.
    pub x: i32,
    /// Top screen coordinate in points.
    pub y: i32,
    /// Width in points.
    pub width: i32,
    /// Height in points.
    pub height: i32,
}

/// Build an AppleScript action that reopens and aligns every window in `windows`.
///
/// Finder entries open a dedicated Finder window targeting each saved folder
/// and apply its exact `{left, top, right, bottom}` bounds; other apps activate
/// and position their windows through System Events.
#[must_use]
pub fn window_layout(windows: &[WindowSnapshot]) -> Action {
    use std::collections::BTreeMap;
    use std::fmt::Write as _;

    let mut script = String::new();
    let mut finder_windows: Vec<&WindowSnapshot> = Vec::new();
    let mut app_windows: BTreeMap<&str, Vec<&WindowSnapshot>> = BTreeMap::new();
    for win in windows {
        if win.bundle_id.eq_ignore_ascii_case("com.apple.finder") {
            finder_windows.push(win);
        } else {
            app_windows.entry(&win.bundle_id).or_default().push(win);
        }
    }

    if !finder_windows.is_empty() {
        script.push_str("tell application \"Finder\"\n  activate\n");
        for (idx, win) in finder_windows.iter().enumerate() {
            let n = idx + 1;
            let right = win.x.saturating_add(win.width.max(120));
            let bottom = win.y.saturating_add(win.height.max(120));
            let _ = writeln!(script, "  try");
            if let Some(path) = win.path.as_deref().filter(|p| !p.is_empty()) {
                let _ = writeln!(
                    script,
                    "    set targetFolder to POSIX file {} as alias",
                    applescript_string(path)
                );
                let _ = writeln!(
                    script,
                    "    if (count of Finder windows) >= {n} then\n      set w to Finder window {n}\n      set target of w to targetFolder\n    else\n      set w to make new Finder window to targetFolder\n    end if"
                );
            } else {
                let _ = writeln!(
                    script,
                    "    if (count of Finder windows) >= {n} then\n      set w to Finder window {n}\n    else\n      set w to make new Finder window\n    end if"
                );
            }
            let _ = writeln!(
                script,
                "    set bounds of w to {{{}, {}, {}, {}}}",
                win.x, win.y, right, bottom
            );
            let _ = writeln!(script, "  end try");
        }
        script.push_str("end tell\n");
    }

    for (bundle_id, wins) in app_windows {
        let Some(first) = wins.first() else {
            continue;
        };
        let _ = writeln!(
            script,
            "try\n  tell application id {} to activate\n  delay 0.25",
            applescript_string(bundle_id)
        );
        let _ = writeln!(
            script,
            "  tell application \"System Events\"\n    tell process {}",
            applescript_string(&first.app_name)
        );
        for (idx, win) in wins.iter().enumerate() {
            let n = idx + 1;
            let _ = writeln!(
                script,
                "      try\n        set position of window {n} to {{{}, {}}}\n        set size of window {n} to {{{}, {}}}\n      end try",
                win.x,
                win.y,
                win.width.max(120),
                win.height.max(120)
            );
        }
        script.push_str("    end tell\n  end tell\nend try\n");
    }

    Action::RunAppleScript(script.trim_end().to_owned())
}

/// How the windows of a [`tiled_windows`] layout share the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    /// Next to each other, at full height.
    Columns,
    /// Above each other, at full width.
    Rows,
    /// An even grid.
    Grid,
    /// The first window on the left half, the others stacked on the right.
    MainAndStack,
}

/// What one window of a [`tiled_windows`] layout shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutWindow {
    /// A Finder window at this folder.
    Folder(String),
    /// The front window of the app with this bundle id.
    App(String),
}

impl Arrangement {
    /// Where each of `count` windows goes, as `[x, y, w, h]` in thousandths of the
    /// screen's free area.
    #[must_use]
    pub fn places(self, count: usize) -> Vec<[usize; 4]> {
        // Edges are computed, not summed, so the last window reaches the border.
        let slice = |index: usize, of: usize| (1000 * index / of, 1000 * (index + 1) / of);
        (0..count)
            .map(|index| {
                let ((left, right), (top, bottom)) = match self {
                    Self::Columns => (slice(index, count), (0, 1000)),
                    Self::Rows => ((0, 1000), slice(index, count)),
                    Self::Grid => {
                        let columns = (1..=count).find(|side| side * side >= count).unwrap_or(1);
                        let line = index / columns;
                        // A short last line still fills the width.
                        let in_line = columns.min(count - line * columns);
                        (
                            slice(index % columns, in_line),
                            slice(line, count.div_ceil(columns)),
                        )
                    }
                    Self::MainAndStack if count == 1 => ((0, 1000), (0, 1000)),
                    Self::MainAndStack if index == 0 => ((0, 500), (0, 1000)),
                    Self::MainAndStack => ((500, 1000), slice(index - 1, count - 1)),
                };
                [left, top, right - left, bottom - top]
            })
            .collect()
    }
}

/// The handlers every [`tiled_windows`] script shares. The screen is the one the
/// pointer is on when the layout opens; its menu bar and Dock stay free.
const TILE_HANDLERS: &str = r#"property used : {}
property area : {}

on readArea()
  set js to "ObjC.import('AppKit'); const all = $.NSScreen.screens.js, p = $.NSEvent.mouseLocation; const s = all.find(s => $.NSMouseInRect(p, s.frame, false)) || all[0]; const v = s.visibleFrame, h = all[0].frame.size.height; [v.origin.x, h - v.origin.y - v.size.height, v.size.width, v.size.height].map(Math.round).join(' ')"
  set found to {}
  set saved to AppleScript's text item delimiters
  set AppleScript's text item delimiters to " "
  set parts to text items of (do shell script "/usr/bin/osascript -l JavaScript -e " & quoted form of js)
  set AppleScript's text item delimiters to saved
  repeat with part in parts
    set end of found to (part as integer)
  end repeat
  set my area to found
end readArea

on place(fx, fy, fw, fh)
  if my area is {} then my readArea()
  set {ax, ay, aw, ah} to my area
  return {round (ax + aw * fx / 1000 + 4), round (ay + ah * fy / 1000 + 4), round (aw * fw / 1000 - 8), round (ah * fh / 1000 - 8)}
end place

on openFolder(folderPath, spot)
  try
    set {l, t, w, h} to spot
    set targetFolder to (POSIX file folderPath) as alias
    tell application "Finder"
      set found to missing value
      repeat with c in (get Finder windows)
        try
          if found is missing value and ((target of c) as alias) is targetFolder and my used does not contain (id of c) then set found to contents of c
        end try
      end repeat
      if found is missing value then set found to make new Finder window to targetFolder
      set end of my used to id of found
      try
        set collapsed of found to false
      end try
      set bounds of found to {l, t, l + w, t + h}
      set index of found to 1
      activate
    end tell
  end try
end openFolder

on openApp(bundleId, spot)
  try
    set {l, t, w, h} to spot
    do shell script "/usr/bin/open -b " & quoted form of bundleId
    tell application "System Events"
      repeat 30 times
        if exists (first process whose bundle identifier is bundleId) then
          if exists window 1 of (first process whose bundle identifier is bundleId) then exit repeat
        end if
        delay 0.1
      end repeat
      tell window 1 of (first process whose bundle identifier is bundleId)
        set position to {l, t}
        set size to {w, h}
        set position to {l, t}
      end tell
    end tell
  end try
end openApp
"#;

/// Open every window of `windows` and tile them as `arrangement`, on the screen
/// the pointer is on. A Finder window already at a folder is reused.
#[must_use]
pub fn tiled_windows(arrangement: Arrangement, windows: &[LayoutWindow]) -> Action {
    use std::fmt::Write as _;

    let mut script = TILE_HANDLERS.to_owned();
    let mut steps = String::new();
    // Every place is worked out first, so moving the pointer meanwhile is harmless.
    for (index, ([x, y, w, h], window)) in arrangement
        .places(windows.len())
        .into_iter()
        .zip(windows)
        .enumerate()
    {
        let _ = writeln!(script, "set spot{index} to my place({x}, {y}, {w}, {h})");
        let _ = match window {
            LayoutWindow::Folder(path) => writeln!(
                steps,
                "my openFolder({}, spot{index})",
                applescript_string(path)
            ),
            LayoutWindow::App(id) => {
                writeln!(steps, "my openApp({}, spot{index})", applescript_string(id))
            }
        };
    }
    script.push_str(&steps);
    Action::RunAppleScript(script.trim_end().to_owned())
}

/// `text` as an AppleScript string literal: `\` and `"` are escaped.
fn applescript_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        if matches!(ch, '\\' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// `text` as one POSIX shell word: single-quoted, each `'` written as `'\''`.
fn sh_single_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applescript_string_escapes_backslash_and_quote() {
        assert_eq!(applescript_string(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(applescript_string("$HOME 'x'"), "\"$HOME 'x'\"");
    }

    #[test]
    fn sh_single_quoted_escapes_single_quotes() {
        assert_eq!(sh_single_quoted("it's"), r"'it'\''s'");
        assert_eq!(sh_single_quoted(r#"$HOME "x" \"#), r#"'$HOME "x" \'"#);
    }

    #[test]
    fn terminal_command_round_trips_hostile_text() {
        let Action::RunAppleScript(script) = terminal_command(r#"echo "a" 'b' \ $HOME"#) else {
            panic!("expected an AppleScript action");
        };
        assert_eq!(
            script,
            "tell application \"Terminal\"\nactivate\ndo script \
             \"echo \\\"a\\\" 'b' \\\\ $HOME\"\nend tell"
        );
    }

    #[test]
    fn every_arrangement_covers_the_screen_without_overlap() {
        for arrangement in [
            Arrangement::Columns,
            Arrangement::Rows,
            Arrangement::Grid,
            Arrangement::MainAndStack,
        ] {
            for count in 1..=9 {
                let places = arrangement.places(count);
                assert_eq!(places.len(), count);
                let area: usize = places.iter().map(|[_, _, w, h]| w * h).sum();
                assert_eq!(area, 1_000_000, "{arrangement:?} of {count}");
                for (index, a) in places.iter().enumerate() {
                    for b in &places[index + 1..] {
                        let apart = |axis: usize| {
                            a[axis] + a[axis + 2] <= b[axis] || b[axis] + b[axis + 2] <= a[axis]
                        };
                        assert!(apart(0) || apart(1), "{arrangement:?} of {count}");
                    }
                }
            }
        }
    }

    #[test]
    fn tiled_windows_quotes_paths_and_places_each_window() {
        let Action::RunAppleScript(script) = tiled_windows(
            Arrangement::Columns,
            &[
                LayoutWindow::Folder("/a \"b\"".into()),
                LayoutWindow::App("com.x".into()),
            ],
        ) else {
            panic!("expected an AppleScript action");
        };
        assert!(script.contains("set spot1 to my place(500, 0, 500, 1000)"));
        assert!(script.contains(r#"my openFolder("/a \"b\"", spot0)"#));
        assert!(script.ends_with(r#"my openApp("com.x", spot1)"#));
    }

    #[test]
    fn terminal_command_plain() {
        assert_eq!(
            terminal_command("forti1"),
            Action::RunAppleScript(
                "tell application \"Terminal\"\nactivate\ndo script \"forti1\"\nend tell".into()
            )
        );
    }

    #[test]
    fn apple_shortcut_quotes_the_name() {
        assert_eq!(
            apple_shortcut("vpn0"),
            Action::RunShellCommand("/usr/bin/shortcuts run 'vpn0'".into())
        );
        assert_eq!(
            apple_shortcut("Bob's $HOME"),
            Action::RunShellCommand(r"/usr/bin/shortcuts run 'Bob'\''s $HOME'".into())
        );
    }

    #[test]
    fn shortcut_in_app_opens_waits_then_presses() {
        let combo: KeyCombo = "Cmd+T".parse().expect("valid chord");
        assert_eq!(
            shortcut_in_app("company.thebrowser.Browser", combo.clone()),
            Action::Workflow(vec![
                WorkflowStep::RunShellCommand(
                    "/usr/bin/open -b 'company.thebrowser.Browser'".into()
                ),
                WorkflowStep::Delay { millis: 350 },
                WorkflowStep::PressKey(combo),
            ])
        );
    }
}
