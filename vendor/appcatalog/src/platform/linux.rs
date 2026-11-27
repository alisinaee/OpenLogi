//! Linux catalog and foreground-application backends.
//!
//! Catalog entries come from the XDG desktop-entry search path. Foreground
//! observation uses EWMH on X11 and `wlr-foreign-toplevel-management` on
//! wlroots-based Wayland compositors.

mod wlr;

use std::collections::HashSet;
use std::env;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use freedesktop_desktop_entry::{DesktopEntry, Iter};
use x11rb::connection::Connection as _;
use x11rb::properties::WmClass;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

use crate::{Application, ApplicationIdentity, ForegroundApplication, IconSource, Result};

#[expect(
    clippy::unnecessary_wraps,
    reason = "all platform backends share the public fallible API"
)]
pub(crate) fn applications() -> Result<Vec<Application>> {
    let locales = language_preferences();
    let entries = Iter::new(xdg_application_dirs().into_iter()).entries(Some(&locales));
    let path = env::var_os("PATH");
    Ok(applications_from_entries(
        entries,
        &locales,
        path.as_deref(),
    ))
}

fn applications_from_entries(
    entries: impl IntoIterator<Item = DesktopEntry>,
    locales: &[String],
    path: Option<&OsStr>,
) -> Vec<Application> {
    let mut seen = HashSet::new();
    let mut applications = Vec::new();

    for entry in entries {
        // Iteration follows XDG precedence. A higher-priority Hidden entry is
        // a tombstone and must suppress a lower-priority entry with the same ID.
        if !seen.insert(entry.id().to_owned()) {
            continue;
        }
        if entry.hidden() || entry.no_display() || entry.type_() != Some("Application") {
            continue;
        }
        if let Some(application) = application_from_entry(&entry, locales, path) {
            applications.push(application);
        }
    }

    applications.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.registration.cmp(&right.registration))
    });
    applications
}

fn application_from_entry(
    entry: &DesktopEntry,
    locales: &[String],
    path: Option<&OsStr>,
) -> Option<Application> {
    let name = entry
        .full_name(locales)
        .filter(|name| !name.trim().is_empty())?
        .into_owned();
    let desktop_id = entry.id().to_owned();
    let mut identities = vec![
        ApplicationIdentity::new(crate::IdentityKind::LinuxDesktopId, desktop_id.clone()),
        ApplicationIdentity::new(crate::IdentityKind::LinuxWaylandAppId, desktop_id.clone()),
    ];

    push_identity(
        &mut identities,
        crate::IdentityKind::LinuxStartupWmClass,
        entry.startup_wm_class(),
    );
    if entry.flatpak() != Some(desktop_id.as_str()) {
        push_identity(
            &mut identities,
            crate::IdentityKind::LinuxWaylandAppId,
            entry.flatpak(),
        );
    }

    let icon = entry.icon().filter(|icon| !icon.is_empty()).map(|icon| {
        let path = Path::new(icon);
        if path.is_absolute() {
            IconSource::File(path.to_owned())
        } else {
            IconSource::Theme(icon.to_owned())
        }
    });

    Some(Application {
        name,
        identities,
        executable: entry.exec().and_then(shlex::split).and_then(|parts| {
            parts
                .first()
                .and_then(|command| resolve_executable(command, path))
        }),
        registration: entry.path.clone(),
        icon,
    })
}

fn push_identity(
    identities: &mut Vec<ApplicationIdentity>,
    kind: crate::IdentityKind,
    value: Option<&str>,
) {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return;
    };
    if !identities
        .iter()
        .any(|identity| identity.kind() == kind && identity.value() == value)
    {
        identities.push(ApplicationIdentity::new(kind, value));
    }
}

fn resolve_executable(command: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    if command.contains('%') {
        return None;
    }
    let command = Path::new(command);
    if command.is_absolute() {
        return is_executable(command).then(|| command.to_owned());
    }
    if command.components().count() != 1 {
        return None;
    }

    env::split_paths(path?).find_map(|directory| {
        let candidate = directory.join(command);
        is_executable(&candidate).then_some(candidate)
    })
}

fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

fn xdg_application_dirs() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    if let Some(data_home) = env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        directories.push(data_home.join("applications"));
    } else if let Some(home) = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        directories.push(home.join(".local/share/applications"));
    }

    let data_dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    directories.extend(
        env::split_paths(&data_dirs)
            .filter(|path| path.is_absolute())
            .map(|path| path.join("applications")),
    );
    directories
}

fn language_preferences() -> Vec<String> {
    let mut requested = env::var("LANGUAGE")
        .ok()
        .into_iter()
        .flat_map(|value| value.split(':').map(str::to_owned).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    if let Some(locale) = env::var("LC_ALL")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            env::var("LC_MESSAGES")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .or_else(|| env::var("LANG").ok().filter(|value| !value.is_empty()))
    {
        requested.push(locale);
    }

    let mut preferences = Vec::new();
    for locale in requested {
        for variant in locale_variants(&locale) {
            if !preferences.contains(&variant) {
                preferences.push(variant);
            }
        }
    }
    preferences
}

fn locale_variants(locale: &str) -> Vec<String> {
    let locale = locale.trim();
    if locale.is_empty() || matches!(locale, "C" | "POSIX") {
        return Vec::new();
    }

    let (without_codeset, modifier) = locale.split_once('.').map_or_else(
        || {
            locale
                .split_once('@')
                .map_or((locale, None), |(base, modifier)| (base, Some(modifier)))
        },
        |(base, rest)| (base, rest.split_once('@').map(|(_, modifier)| modifier)),
    );
    let language = without_codeset
        .split_once('_')
        .map(|(language, _)| language);
    let mut variants = Vec::with_capacity(4);
    if let Some(modifier) = modifier {
        variants.push(format!("{without_codeset}@{modifier}"));
    }
    variants.push(without_codeset.to_owned());
    if let Some(language) = language {
        if let Some(modifier) = modifier {
            variants.push(format!("{language}@{modifier}"));
        }
        variants.push(language.to_owned());
    }
    variants
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "all platform backends share the public fallible API"
)]
pub(crate) fn foreground_application() -> Result<Option<ForegroundApplication>> {
    Ok(FOREGROUND_SOURCE.foreground_application())
}

/// Icon-theme resolution is not implemented yet; every identity reports no
/// renderable icon rather than an error, matching the crate's best-effort
/// discovery contract.
#[expect(
    clippy::unnecessary_wraps,
    reason = "all platform backends share the public fallible API"
)]
pub(crate) fn application_icon(
    _identity: &ApplicationIdentity,
    _size: u32,
) -> Result<Option<crate::IconBitmap>> {
    Ok(None)
}

pub(super) trait ForegroundSource: Send + Sync {
    fn foreground_application(&self) -> Option<ForegroundApplication>;
}

struct X11Source {
    connection: RustConnection,
    root: Window,
    active_window: Atom,
    process_id: Atom,
}

impl X11Source {
    fn connect() -> Option<Self> {
        let (connection, screen) = RustConnection::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let active_window = intern_atom(&connection, b"_NET_ACTIVE_WINDOW")?;
        let process_id = intern_atom(&connection, b"_NET_WM_PID")?;
        Some(Self {
            connection,
            root,
            active_window,
            process_id,
        })
    }

    fn active_window(&self) -> Option<Window> {
        let window = self
            .connection
            .get_property(false, self.root, self.active_window, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()?;
        (window != 0).then_some(window)
    }

    fn window_process_id(&self, window: Window) -> Option<u32> {
        self.connection
            .get_property(false, window, self.process_id, AtomEnum::CARDINAL, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
    }
}

impl ForegroundSource for X11Source {
    fn foreground_application(&self) -> Option<ForegroundApplication> {
        let window = self.active_window()?;
        let wm_class = WmClass::get(&self.connection, window)
            .ok()?
            .reply_unchecked()
            .ok()??;
        let class = std::str::from_utf8(wm_class.class())
            .ok()?
            .trim()
            .to_owned();
        if class.is_empty() {
            return None;
        }
        let process_id = self.window_process_id(window);
        let executable =
            process_id.and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok());

        Some(ForegroundApplication {
            name: None,
            identities: vec![ApplicationIdentity::new(
                crate::IdentityKind::LinuxStartupWmClass,
                class,
            )],
            process_id,
            executable,
        })
    }
}

fn intern_atom(connection: &RustConnection, name: &[u8]) -> Option<Atom> {
    connection
        .intern_atom(false, name)
        .ok()?
        .reply()
        .ok()
        .map(|reply| reply.atom)
}

struct NullSource;

impl ForegroundSource for NullSource {
    fn foreground_application(&self) -> Option<ForegroundApplication> {
        None
    }
}

fn detect_foreground_source() -> Box<dyn ForegroundSource> {
    let wayland = env::var("XDG_SESSION_TYPE").is_ok_and(|value| value == "wayland")
        || env::var_os("WAYLAND_DISPLAY").is_some();
    if wayland && let Some(source) = wlr::WlrSource::connect() {
        return Box::new(source);
    }
    X11Source::connect().map_or_else(
        || Box::new(NullSource) as Box<dyn ForegroundSource>,
        |source| Box::new(source) as Box<dyn ForegroundSource>,
    )
}

static FOREGROUND_SOURCE: LazyLock<Box<dyn ForegroundSource>> =
    LazyLock::new(detect_foreground_source);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_desktop_entry_with_native_identities() {
        let entry = DesktopEntry::from_str(
            "/usr/share/applications/org.example.Editor.desktop",
            "[Desktop Entry]\nType=Application\nName=Editor\nStartupWMClass=Editor\nX-Flatpak=org.example.Editor\nIcon=editor\nExec=missing-editor %U\n",
            None::<&[&str]>,
        )
        .unwrap_or_else(|error| panic!("fixture should parse: {error}"));

        let application = application_from_entry(&entry, &[], Some(OsStr::new("/missing")))
            .unwrap_or_else(|| panic!("entry has a name"));

        assert_eq!(application.name, "Editor");
        assert_eq!(application.registration, entry.path);
        assert_eq!(application.icon, Some(IconSource::Theme("editor".into())));
        assert!(application.executable.is_none());
        assert!(application.identities.contains(&ApplicationIdentity::new(
            crate::IdentityKind::LinuxDesktopId,
            "org.example.Editor",
        )));
        assert!(application.identities.contains(&ApplicationIdentity::new(
            crate::IdentityKind::LinuxStartupWmClass,
            "Editor",
        )));
    }

    #[test]
    fn rejects_relative_executable_paths() {
        assert_eq!(
            resolve_executable("bin/editor", Some(OsStr::new("/usr/bin"))),
            None
        );
    }

    #[test]
    fn locale_preferences_strip_codeset_and_preserve_fallback_order() {
        assert_eq!(
            locale_variants("sr_RS.UTF-8@latin"),
            ["sr_RS@latin", "sr_RS", "sr@latin", "sr"]
        );
        assert!(locale_variants("C").is_empty());
    }

    #[test]
    fn higher_priority_hidden_entry_suppresses_lower_registration() {
        let user = DesktopEntry::from_str(
            "/home/me/.local/share/applications/editor.desktop",
            "[Desktop Entry]\nType=Application\nName=Editor\nHidden=true\n",
            None::<&[&str]>,
        )
        .unwrap_or_else(|error| panic!("user fixture should parse: {error}"));
        let system = DesktopEntry::from_str(
            "/usr/share/applications/editor.desktop",
            "[Desktop Entry]\nType=Application\nName=Editor\n",
            None::<&[&str]>,
        )
        .unwrap_or_else(|error| panic!("system fixture should parse: {error}"));

        assert!(applications_from_entries([user, system], &[], None).is_empty());
    }
}
