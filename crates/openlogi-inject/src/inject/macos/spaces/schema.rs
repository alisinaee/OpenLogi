//! What each desktop holds, for the desktop switcher: which apps have windows
//! on it and where those sit, read after a switch is confirmed.
//!
//! The window-to-Space mapping is SkyLight's `SLSCopyWindowsWithOptionsAndTags`
//! (read-only, like the Space list beside it); the owner, frame and layer of
//! each window come from the public `CGWindowListCopyWindowInfo`. Window
//! *titles* are never read, which is what keeps this clear of the Screen
//! Recording permission. Each app's icon is rendered once into a PNG in the
//! data directory, which the overlay then loads as a plain file.
//!
//! Everything here is bounded: a read past its budget, or any failure, gives
//! `None`, and the switcher falls back to plain numbered boxes.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use core_graphics::display::CGDisplay;
use objc2::AnyThread as _;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSBitmapImageFileType, NSBitmapImageRep,
    NSBitmapImageRepPropertyKey, NSImage, NSRunningApplication, NSWorkspace,
};
use objc2_core_foundation::{CFArray, CFNumber, CFRetained, CFType};
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use openlogi_core::app::ForegroundApp;
use openlogi_core::desktop_schema::{
    DesktopSchema, Frame, MAX_APPS, MAX_ICONS, MAX_SPACES, MAX_WINDOWS, SchemaApp, SchemaWindow,
    SpaceSchema, UnitRect,
};
use openlogi_core::switcher_rows::SwitcherWindow;

use super::super::app_services;
use super::{API, Dictionary, SpaceState, dictionary, get, number};

/// `SLSCopyWindowsWithOptionsAndTags`' option set that lists every window on a
/// Space, minimised and off-screen ones included (the set yabai and Windows
/// Manager use).
const WINDOW_OPTIONS: u32 = 0x7;
/// [`WINDOW_OPTIONS`] without the minimised windows.
const SHOWN_WINDOW_OPTIONS: u32 = 0x2;
/// The side, in points, the icon is rendered for; the overlay draws it
/// smaller, at up to 3x.
const ICON_POINTS: f64 = 64.0;

type CopyWindows =
    unsafe extern "C" fn(c_int, u32, *const CFArray, u32, *mut u64, *mut u64) -> *mut CFArray;

static COPY_WINDOWS: LazyLock<Option<CopyWindows>> = LazyLock::new(|| {
    let symbol = app_services::sky_light_symbol(c"SLSCopyWindowsWithOptionsAndTags")?;
    // SAFETY: the resolved SPI has the CFArrayRef(int, uint32_t, CFArrayRef,
    // uint32_t, uint64_t*, uint64_t*) C ABI and Copy ownership.
    Some(unsafe { std::mem::transmute::<*mut std::ffi::c_void, CopyWindows>(symbol) })
});

/// One window of the catalog.
#[derive(Clone, Copy, Debug)]
struct Window {
    id: u32,
    pid: c_int,
    frame: Frame,
}

/// An app as the switcher names it.
#[derive(Clone, Debug)]
struct AppInfo {
    id: String,
    name: String,
    bundle: String,
}

/// Read the desktops of `display` from `state`, within `budget`.
pub(super) fn gather(display: u32, state: &SpaceState, budget: Duration) -> Option<DesktopSchema> {
    let deadline = Instant::now() + budget;
    let started = Instant::now();
    let copy_windows = (*COPY_WINDOWS)?;
    let api = API.as_ref()?;
    // SAFETY: resolved read-only SPI with no arguments.
    let connection = unsafe { (api.connection)() };
    if connection == 0 {
        return None;
    }
    let bounds = CGDisplay::new(display).bounds();
    let display_frame = Frame {
        x: bounds.origin.x,
        y: bounds.origin.y,
        width: bounds.size.width,
        height: bounds.size.height,
    };
    let catalog = catalog()?;

    let mut apps: Vec<(SchemaApp, String)> = Vec::new();
    let mut app_index: HashMap<String, u16> = HashMap::new();
    let mut by_pid: HashMap<c_int, Option<u16>> = HashMap::new();
    let mut spaces = Vec::new();
    for &space in state.ordered.iter().take(MAX_SPACES) {
        if Instant::now() >= deadline {
            tracing::debug!("desktop schema: out of time reading windows");
            return None;
        }
        let members = space_windows(copy_windows, connection, space)?;
        let mut windows = Vec::new();
        // The catalog is front-to-back, which the map keeps.
        for window in catalog.iter().filter(|w| members.contains(&w.id)) {
            if windows.len() >= MAX_WINDOWS {
                break;
            }
            let Some(frame) = UnitRect::within(display_frame, window.frame) else {
                continue;
            };
            let app = *by_pid.entry(window.pid).or_insert_with(|| {
                let info = app_for_pid(window.pid)?;
                if let Some(&known) = app_index.get(&info.id) {
                    return Some(known);
                }
                let index = u16::try_from(apps.len())
                    .ok()
                    .filter(|_| apps.len() < MAX_APPS)?;
                app_index.insert(info.id.clone(), index);
                apps.push((
                    SchemaApp {
                        id: info.id,
                        name: info.name,
                        icon: None,
                    },
                    info.bundle,
                ));
                Some(index)
            });
            // Apps keep invisible twins of a window (shadows, tab strips) at
            // the very same frame; one outline is enough.
            if let Some(app) = app.filter(|&app| {
                !windows
                    .iter()
                    .any(|w: &SchemaWindow| w.app == app && w.frame == frame)
            }) {
                windows.push(SchemaWindow { app, frame });
            }
        }
        spaces.push(SpaceSchema {
            fullscreen: state.fullscreen.contains(&space),
            windows,
        });
    }

    let mut schema = DesktopSchema {
        apps: apps.iter().map(|(app, _)| app.clone()).collect(),
        spaces,
    };
    attach_icons(&mut schema, &apps, deadline);
    tracing::debug!(
        elapsed = ?started.elapsed(),
        spaces = schema.spaces.len(),
        apps = schema.apps.len(),
        "desktop schema read"
    );
    Some(schema)
}

/// The windows the app switcher lists, front-most first, and the icon file of
/// each app that owns one, rendered now when it is not on disk yet. Titles
/// stay empty for the same reason the desktop map keeps none.
pub(crate) fn open_windows() -> (Vec<SwitcherWindow>, BTreeMap<String, String>) {
    let Some(catalog) = catalog() else {
        return (Vec::new(), BTreeMap::new());
    };
    let mut apps: HashMap<c_int, Option<AppInfo>> = HashMap::new();
    let mut windows = Vec::new();
    for window in without_leftovers(catalog) {
        let info = apps
            .entry(window.pid)
            .or_insert_with(|| app_for_pid(window.pid))
            .clone();
        if let Some(info) = info {
            windows.push(SwitcherWindow {
                id: window.id,
                pid: window.pid,
                app: ForegroundApp {
                    id: info.id,
                    display_name: info.name,
                },
                title: String::new(),
            });
        }
    }
    let mut icons = BTreeMap::new();
    let Ok(dir) = openlogi_core::paths::data_dir().map(|dir| dir.join("desktop-icons")) else {
        return (windows, icons);
    };
    for info in apps.into_values().flatten() {
        let file = dir.join(icon_file_name(&info.id, Path::new(&info.bundle)));
        let ready = ensure_icon(&info.bundle, &file, true);
        if let Some(path) = ready.then(|| file.to_str()).flatten() {
            icons.insert(info.id, path.to_owned());
        }
    }
    (windows, icons)
}

/// The windows that sit on some Space: with the minimised ones, and without.
/// A window in neither is a leftover the window server keeps for a closed one.
fn windows_on_spaces() -> Option<(HashSet<u32>, HashSet<u32>)> {
    let copy = (*COPY_WINDOWS)?;
    let api = API.as_ref()?;
    // SAFETY: resolved read-only SPI with no arguments.
    let connection = unsafe { (api.connection)() };
    if connection == 0 {
        return None;
    }
    let (mut all, mut shown) = (HashSet::new(), HashSet::new());
    for space in api.all_spaces(connection) {
        all.extend(space_windows_with(copy, connection, space, WINDOW_OPTIONS)?);
        shown.extend(space_windows_with(
            copy,
            connection,
            space,
            SHOWN_WINDOW_OPTIONS,
        )?);
    }
    (!all.is_empty()).then_some((all, shown))
}

/// How present a running app is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppPresence {
    /// It has an open window on some Space.
    Open,
    /// Every window is minimised, or the app is hidden.
    Minimised,
    /// It runs with no window.
    Windowless,
}

/// Every ordinary running app and how present it is. Empty when the window
/// server cannot say.
pub(crate) fn app_presence() -> BTreeMap<String, AppPresence> {
    let (Some((all, shown)), Some(catalog)) = (windows_on_spaces(), catalog()) else {
        return BTreeMap::new();
    };
    let mut presence = BTreeMap::new();
    for app in &NSWorkspace::sharedWorkspace().runningApplications() {
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular {
            continue;
        }
        let Some(id) = app.bundleIdentifier() else {
            continue;
        };
        let pid = app.processIdentifier();
        let mut own = catalog.iter().filter(|window| window.pid == pid);
        let state = if own.clone().any(|window| shown.contains(&window.id)) && !app.isHidden() {
            AppPresence::Open
        } else if own.any(|window| all.contains(&window.id)) {
            AppPresence::Minimised
        } else {
            AppPresence::Windowless
        };
        presence.insert(id.to_string(), state);
    }
    presence
}

/// `catalog` without leftovers of closed windows. An app with nothing but
/// leftovers keeps one, so it is still listed and choosing it reopens it.
fn without_leftovers(catalog: Vec<Window>) -> Vec<Window> {
    let Some((all, _)) = windows_on_spaces() else {
        return catalog;
    };
    let real: HashSet<c_int> = catalog
        .iter()
        .filter(|window| all.contains(&window.id))
        .map(|window| window.pid)
        .collect();
    let mut kept = HashSet::new();
    catalog
        .into_iter()
        .filter(|window| {
            all.contains(&window.id) || (!real.contains(&window.pid) && kept.insert(window.pid))
        })
        .collect()
}

/// Every normal window of every Space, front-most first, from the window list
/// (no titles: the title key is never read).
fn catalog() -> Option<Vec<Window>> {
    let list = CGWindowListCopyWindowInfo(CGWindowListOption::OptionAll, 0)?;
    // SAFETY: the window list is an array of CF dictionaries, each downcast
    // before use.
    let list = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(list) };
    let own = std::process::id();
    let mut windows = Vec::new();
    for entry in list {
        let Some(info) = dictionary(entry) else {
            continue;
        };
        let (Some(id), Some(pid), Some(layer)) = (
            number(&info, "kCGWindowNumber"),
            number(&info, "kCGWindowOwnerPID"),
            number(&info, "kCGWindowLayer"),
        ) else {
            continue;
        };
        // Layer 0 is the ordinary window layer: menus, the Dock, overlays and
        // status items live above it.
        if layer != 0 || pid == u64::from(own) {
            continue;
        }
        if float(&info, "kCGWindowAlpha").is_some_and(|alpha| alpha < 0.05) {
            continue;
        }
        let Some(bounds) = get(&info, "kCGWindowBounds").and_then(dictionary) else {
            continue;
        };
        let (Some(x), Some(y), Some(width), Some(height)) = (
            float(&bounds, "X"),
            float(&bounds, "Y"),
            float(&bounds, "Width"),
            float(&bounds, "Height"),
        ) else {
            continue;
        };
        let (Ok(id), Ok(pid)) = (u32::try_from(id), c_int::try_from(pid)) else {
            continue;
        };
        windows.push(Window {
            id,
            pid,
            frame: Frame {
                x,
                y,
                width,
                height,
            },
        });
    }
    Some(windows)
}

fn float(info: &Dictionary, key: &'static str) -> Option<f64> {
    get(info, key)?.downcast::<CFNumber>().ok()?.as_f64()
}

/// The ids of the windows on `space`.
fn space_windows(copy: CopyWindows, connection: c_int, space: u64) -> Option<HashSet<u32>> {
    space_windows_with(copy, connection, space, WINDOW_OPTIONS)
}

/// The ids of the windows on `space` that `options` lists.
fn space_windows_with(
    copy: CopyWindows,
    connection: c_int,
    space: u64,
    options: u32,
) -> Option<HashSet<u32>> {
    let space = CFNumber::new_i64(i64::try_from(space).ok()?);
    let spaces = CFArray::from_retained_objects(&[space]);
    let (mut set_tags, mut clear_tags) = (0_u64, 0_u64);
    // SAFETY: the connection is this process's; `spaces` is a live CFArray of
    // CFNumbers and both tag pointers are valid for writes. The Copy-rule
    // result is owned or null.
    let ids = NonNull::new(unsafe {
        copy(
            connection,
            0,
            (&raw const *spaces).cast(),
            options,
            &raw mut set_tags,
            &raw mut clear_tags,
        )
    })?;
    // SAFETY: adopt the Copy-rule result once.
    let ids = unsafe { CFRetained::from_raw(ids) };
    // SAFETY: the result is an array of CFNumber window ids, each downcast.
    let ids = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(ids) };
    Some(
        ids.into_iter()
            .filter_map(|id| {
                let id = id.downcast::<CFNumber>().ok()?.as_i64()?;
                u32::try_from(id).ok()
            })
            .collect(),
    )
}

/// The ordinary app behind `pid`. Background agents and accessory apps do not
/// count: their windows are not what a desktop is "of".
fn app_for_pid(pid: c_int) -> Option<AppInfo> {
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    if app.activationPolicy() != NSApplicationActivationPolicy::Regular {
        return None;
    }
    let id = app.bundleIdentifier()?.to_string();
    let bundle = app.bundleURL()?.path()?.to_string();
    let name = app
        .localizedName()
        .map_or_else(|| id.clone(), |name| name.to_string());
    Some(AppInfo { id, name, bundle })
}

/// Give the apps the tiles will show an icon: from the cache when it is there,
/// rendered now while `deadline` allows, otherwise rendered in the background
/// for the next switch.
fn attach_icons(schema: &mut DesktopSchema, apps: &[(SchemaApp, String)], deadline: Instant) {
    let mut wanted: Vec<u16> = Vec::new();
    for space in 0..schema.spaces.len() {
        for app in schema.top_app_indices(space, MAX_ICONS) {
            if !wanted.contains(&app) {
                wanted.push(app);
            }
        }
    }
    for index in 0..apps.len() {
        if let Ok(idx) = u16::try_from(index)
            && !wanted.contains(&idx)
        {
            wanted.push(idx);
        }
    }
    let Ok(dir) = openlogi_core::paths::data_dir().map(|dir| dir.join("desktop-icons")) else {
        return;
    };
    let mut later = Vec::new();
    for index in wanted {
        let Some((app, bundle)) = apps.get(usize::from(index)) else {
            continue;
        };
        let file = dir.join(icon_file_name(&app.id, Path::new(bundle)));
        let ready = ensure_icon(bundle, &file, Instant::now() < deadline);
        if !ready {
            later.push((bundle.clone(), file));
            continue;
        }
        if !file.with_extension("color.png").exists() {
            later.push((bundle.clone(), file.clone()));
        }
        if let Some(app) = schema.apps.get_mut(usize::from(index)) {
            app.icon = file.to_str().map(str::to_owned);
        }
    }
    if !later.is_empty() {
        render_in_background(later);
    }
}

/// `<bundle id>-<bundle mtime>.png`: a new version of an app has a new name,
/// so a stale icon is never reused.
fn icon_file_name(id: &str, bundle: &Path) -> String {
    let stamp = std::fs::metadata(bundle)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    let id: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{id}-{stamp}.png")
}

/// Icons already being rendered by a background thread.
static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn render_in_background(jobs: Vec<(String, PathBuf)>) {
    let jobs: Vec<_> = {
        let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        jobs.into_iter()
            .filter(|(_, file)| {
                let fresh = !pending.contains(file);
                if fresh {
                    pending.push(file.clone());
                }
                fresh
            })
            .collect()
    };
    if jobs.is_empty() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("openlogi-icons".into())
        .spawn(move || {
            for (bundle, file) in jobs {
                autoreleasepool(|_| {
                    let _ = ensure_icon(&bundle, &file, true);
                });
                PENDING
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .retain(|pending| *pending != file);
            }
        });
    if let Err(error) = spawned {
        tracing::debug!(%error, "desktop icons: no background thread");
        PENDING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

/// Ensure both the display icon `file` and its original full-colour companion
/// `<stem>.color.png` exist, rendering them when `allow_render` is true.
fn ensure_icon(bundle: &str, file: &Path, allow_render: bool) -> bool {
    let color_file = file.with_extension("color.png");
    if !color_file.exists() && allow_render {
        let _ = render_color_icon(bundle, &color_file);
    }
    file.exists() || (allow_render && render_icon(bundle, file))
}

/// Render the icon of the app at `bundle` into `file`, atomically, along with
/// its full-colour original companion `<stem>.color.png`.
fn render_icon(bundle: &str, file: &Path) -> bool {
    let color_file = file.with_extension("color.png");
    if !color_file.exists() {
        let _ = render_color_icon(bundle, &color_file);
    }
    let Some(png) = icon_png(bundle) else {
        return false;
    };
    write_png_atomic(file, &png)
}

/// Render the original untinted icon resource inside `bundle` into `file`.
fn render_color_icon(bundle: &str, file: &Path) -> bool {
    let Some(png) = color_icon_png(bundle) else {
        return false;
    };
    write_png_atomic(file, &png)
}

fn write_png_atomic(file: &Path, png: &[u8]) -> bool {
    let written = (|| {
        std::fs::create_dir_all(file.parent()?).ok()?;
        let temporary = file.with_extension("png.tmp");
        std::fs::write(&temporary, png).ok()?;
        std::fs::rename(&temporary, file).ok()
    })();
    written.is_some()
}

/// Extract a `<string>` value following `<key>{key}</key>` in an XML `Info.plist`.
fn plist_xml_string(xml: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let after_key = xml.split(&needle).nth(1)?;
    let after_open = after_key.split("<string>").nth(1)?;
    let value = after_open.split("</string>").next()?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Locate the app's original full-colour `.icns` (or iOS wrapper `AppIcon*.png`)
/// inside `bundle` so colour extraction sees the true brand colours even when
/// macOS `NSWorkspace::iconForFile` renders a monochrome Clear/Dark icon.
fn find_original_icon_file(bundle: &Path) -> Option<PathBuf> {
    let res = bundle.join("Contents/Resources");
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(xml) = std::fs::read_to_string(bundle.join("Contents/Info.plist")) {
        for key in ["CFBundleIconFile", "CFBundleIconName"] {
            if let Some(val) = plist_xml_string(&xml, key) {
                candidates.push(val);
            }
        }
    }
    if let Some(stem) = bundle.file_stem().and_then(|s| s.to_str()) {
        candidates.push(stem.to_owned());
        candidates.push(stem.replace(' ', ""));
        if let Some(last) = stem.split_whitespace().last() {
            candidates.push(last.to_owned());
        }
    }
    for fallback in ["AppIcon", "icon", "app", "electron", "Code"] {
        candidates.push(fallback.to_owned());
    }
    for candidate in &candidates {
        let file_name = if Path::new(candidate)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("icns"))
        {
            candidate.clone()
        } else {
            format!("{candidate}.icns")
        };
        let direct = res.join(&file_name);
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(entries) = std::fs::read_dir(&res) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(&file_name))
                {
                    return Some(entry.path());
                }
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(&res) {
        let mut icns: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("icns"))
                    && !p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.to_ascii_lowercase().contains("doc"))
            })
            .collect();
        icns.sort();
        if let Some(first) = icns.into_iter().next() {
            return Some(first);
        }
    }
    if let Ok(wrappers) = std::fs::read_dir(bundle.join("Wrapper")) {
        for wrapper in wrappers.flatten() {
            let wpath = wrapper.path();
            if wpath
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("app"))
                && let Ok(files) = std::fs::read_dir(&wpath)
            {
                let mut pngs: Vec<PathBuf> = files
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                            n.starts_with("AppIcon")
                                && Path::new(n)
                                    .extension()
                                    .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                        })
                    })
                    .collect();
                pngs.sort();
                if let Some(best) = pngs.pop() {
                    return Some(best);
                }
            }
        }
    }
    None
}

/// Render an `NSImage` at [`ICON_POINTS`] into PNG bytes.
fn image_to_png(image: &NSImage) -> Option<Vec<u8>> {
    let mut rect = NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(ICON_POINTS, ICON_POINTS),
    );
    // SAFETY: `rect` is a valid pointer for the call; no context or hints.
    let cg_image =
        unsafe { image.CGImageForProposedRect_context_hints(&raw mut rect, None, None) }?;
    let representation = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &cg_image);
    let properties = NSDictionary::<NSBitmapImageRepPropertyKey, AnyObject>::new();
    // SAFETY: an empty properties dictionary of the declared types.
    let data = unsafe {
        representation.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
    }?;
    Some(data.to_vec())
}

/// The PNG of the app's original full-colour icon resource inside `bundle`.
fn color_icon_png(bundle: &str) -> Option<Vec<u8>> {
    let path = find_original_icon_file(Path::new(bundle))?;
    let path_str = path.to_str()?;
    let image: Retained<NSImage> =
        NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(path_str))?;
    image_to_png(&image)
}

/// The PNG of the icon `NSWorkspace` has for the app at `bundle`.
fn icon_png(bundle: &str) -> Option<Vec<u8>> {
    let image = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(bundle));
    image_to_png(&image)
}

/// How long the installed-app catalog is reused before it is read again.
const CATALOG_TTL: Duration = Duration::from_secs(30);

/// Installed apps' bundle identifiers and bundle paths, read again after
/// [`CATALOG_TTL`]. Holding it keeps the switcher designer's two-second poll
/// from re-walking the application folders every time.
/// Each installed app's name and path by id, and when it was read.
type Catalog = (Instant, HashMap<String, (String, PathBuf)>);

static CATALOG: Mutex<Option<Catalog>> = Mutex::new(None);

/// The name and bundle path of every installed app, keyed by its bundle identifier.
fn installed_bundles() -> HashMap<String, (String, PathBuf)> {
    let mut cache = CATALOG.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((read, bundles)) = cache.as_ref()
        && read.elapsed() < CATALOG_TTL
    {
        return bundles.clone();
    }
    let mut bundles: HashMap<String, (String, PathBuf)> = appcatalog::applications()
        .unwrap_or_default()
        .into_iter()
        .flat_map(|app| {
            let installed = (app.name.clone(), app.registration.clone());
            app.identities
                .into_iter()
                .filter(|identity| identity.kind() == appcatalog::IdentityKind::MacBundleIdentifier)
                .map(move |identity| (identity.value().to_owned(), installed.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    // OpenLogi itself may run from outside the application folders.
    if let Some(own) = std::env::current_exe()
        .ok()
        .and_then(|executable| openlogi_core::brand::own_app(&executable))
    {
        bundles.insert(own.id, (own.name, own.bundle));
    }
    *cache = Some((Instant::now(), bundles.clone()));
    bundles
}

/// The name of each installed app in `ids`, keyed by app id.
pub(crate) fn app_names(ids: &[String]) -> BTreeMap<String, String> {
    let bundles = installed_bundles();
    ids.iter()
        .filter_map(|id| Some((id.clone(), bundles.get(id)?.0.clone())))
        .collect()
}

/// The icon file of each installed app in `ids`, keyed by app id. An icon that
/// cannot be drawn within the call's budget is left out, and the next call tries
/// again. Apps that are not installed are left out too.
pub(crate) fn app_icons(ids: &[String]) -> BTreeMap<String, String> {
    let mut icons = BTreeMap::new();
    let Ok(dir) = openlogi_core::paths::data_dir().map(|dir| dir.join("desktop-icons")) else {
        return icons;
    };
    let bundles = installed_bundles();
    let deadline = Instant::now() + Duration::from_millis(400);
    for id in ids {
        let Some((_, bundle)) = bundles.get(id) else {
            continue;
        };
        let file = dir.join(icon_file_name(id, bundle));
        let ready = ensure_icon(&bundle.to_string_lossy(), &file, Instant::now() < deadline);
        if ready && let Some(path) = file.to_str() {
            icons.insert(id.clone(), path.to_owned());
        }
    }
    icons
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_file_name_is_safe_and_versioned() {
        let name = icon_file_name("com.example/App Name", Path::new("/nonexistent"));
        assert_eq!(name, "com.example_App_Name-0.png");
        let here = icon_file_name("a.b", Path::new(env!("CARGO_MANIFEST_DIR")));
        assert!(here.starts_with("a.b-") && !here.ends_with("-0.png"));
    }

    /// Reads this machine's desktops for real: run by hand with `--ignored
    /// --nocapture` to see what the switcher would be sent.
    #[test]
    #[ignore = "reads the live desktop"]
    fn reads_the_live_desktops() {
        let cursor = super::super::cursor_display().expect("a display");
        let api = API.as_ref().expect("SkyLight");
        let uuid = {
            // SAFETY: as in `Native::new`.
            let uuid = NonNull::new(unsafe { (api.display_uuid)(cursor) }).expect("uuid");
            // SAFETY: adopt the Create-rule result once.
            let uuid = unsafe { CFRetained::from_raw(uuid) };
            objc2_core_foundation::CFUUID::new_string(None, Some(&uuid))
                .expect("string")
                .to_string()
        };
        let state = api.state(&uuid).expect("space state");
        let started = Instant::now();
        let schema = gather(cursor, &state, Duration::from_secs(2)).expect("a schema");
        eprintln!("{:?} in {:?}", schema, started.elapsed());
    }
}
