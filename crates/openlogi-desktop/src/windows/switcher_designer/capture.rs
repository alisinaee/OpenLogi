//! Saving the open windows of an app as a tile that puts them back, and the VPN
//! names the Widgets tab offers a switch for.

use std::process::Command;

use gpui::Context;
use openlogi_core::binding::recipe::{WindowSnapshot, window_layout};
use openlogi_core::binding::{ActionRingEntry, ActionRingIcon, RingAction};
use openlogi_core::switcher_layout::{SwitcherSources, TileContent};

use super::SwitcherDesignerView;

/// Bundle id of the Finder, whose windows also remember their folder.
const FINDER: &str = "com.apple.finder";

/// Most windows one tile saves.
const MAX_WINDOWS: usize = 12;

/// The apps with an open window, each once: `(bundle id, name)`.
pub(super) fn open_apps(sources: &SwitcherSources) -> Vec<(String, String)> {
    let mut apps: Vec<(String, String)> = Vec::new();
    for window in &sources.windows {
        if apps.iter().all(|(id, _)| *id != window.app.id) {
            apps.push((window.app.id.clone(), window.app.display_name.clone()));
        }
    }
    apps
}

impl SwitcherDesignerView {
    /// Read the windows of the app `id` and place a tile that restores them.
    pub(super) fn capture_layout(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        self.capture_task = Some(cx.spawn(async move |view, cx| {
            let read = {
                let (id, name) = (id.clone(), name.clone());
                cx.background_executor()
                    .spawn(async move { read_windows(&id, &name) })
                    .await
            };
            let _ = view.update(cx, |this, cx| match layout_tile(&name, &read) {
                Some(content) => this.place_picked(content, cx),
                None => this.show_banner(
                    tr!("switcher_designer.layout_capture_none"),
                    super::NoticeKind::Error,
                    cx,
                ),
            });
        }));
    }
}

/// The tile that restores `windows`. `None` without windows.
fn layout_tile(name: &str, windows: &[WindowSnapshot]) -> Option<TileContent> {
    if windows.is_empty() {
        return None;
    }
    let action = RingAction::new(window_layout(windows)).ok()?;
    let label: String = tr!("switcher_designer.layout_tile", app => name)
        .chars()
        .take(24)
        .collect();
    Some(TileContent::Action(
        ActionRingEntry::new(action)
            .with_label(label)
            .with_icon(ActionRingIcon::Grid),
    ))
}

/// The windows of the app, as AppleScript lists them. Empty when it cannot.
fn read_windows(id: &str, name: &str) -> Vec<WindowSnapshot> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let script = if id == FINDER {
        r#"tell application "Finder"
set out to ""
repeat with w in Finder windows
try
set b to bounds of w
set p to POSIX path of (target of w as alias)
set out to out & (item 1 of b) & tab & (item 2 of b) & tab & ((item 3 of b) - (item 1 of b)) & tab & ((item 4 of b) - (item 2 of b)) & tab & p & linefeed
end try
end repeat
return out
end tell"#
            .to_owned()
    } else {
        if !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Vec::new();
        }
        format!(
            r#"tell application "System Events"
set out to ""
repeat with w in windows of (first process whose bundle identifier is "{id}")
set p to position of w
set s to size of w
set out to out & (item 1 of p) & tab & (item 2 of p) & tab & (item 1 of s) & tab & (item 2 of s) & tab & linefeed
end repeat
return out
end tell"#
        )
    };
    match Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
    {
        Ok(output) if output.status.success() => {
            parse_windows(&String::from_utf8_lossy(&output.stdout), id, name)
        }
        Ok(output) => {
            tracing::warn!(
                error = %String::from_utf8_lossy(&output.stderr).trim(),
                "could not read the windows to save"
            );
            Vec::new()
        }
        Err(error) => {
            tracing::warn!(%error, "could not read the windows to save");
            Vec::new()
        }
    }
}

/// One window a line: x, y, width, height and the folder, between tabs.
fn parse_windows(output: &str, id: &str, name: &str) -> Vec<WindowSnapshot> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let mut number = || fields.next()?.trim().parse::<i32>().ok();
            let (x, y, width, height) = (number()?, number()?, number()?, number()?);
            let path = fields
                .next()
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_owned);
            Some(WindowSnapshot {
                bundle_id: id.to_owned(),
                app_name: name.to_owned(),
                path,
                x,
                y,
                width,
                height,
            })
        })
        .take(MAX_WINDOWS)
        .collect()
}

/// The VPNs of the system's settings, by name. Empty off macOS.
pub(super) fn vpn_names() -> Vec<String> {
    if !cfg!(target_os = "macos") || cfg!(test) {
        return Vec::new();
    }
    let Ok(output) = Command::new("/usr/sbin/scutil")
        .args(["--nc", "list"])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (_, name) = line.split_once('"')?;
            Some(name.split_once('"')?.0.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_parsed_and_make_a_tile() {
        let read = parse_windows("10\t20\t300\t400\t/Users/a/\n\nbad\n", FINDER, "Finder");
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].path.as_deref(), Some("/Users/a/"));
        assert_eq!((read[0].x, read[0].height), (10, 400));
        assert!(layout_tile("Finder", &read).is_some());
        assert!(layout_tile("Finder", &[]).is_none());
    }
}
