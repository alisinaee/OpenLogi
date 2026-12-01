//! Installed-app catalogue for the Add App popover. Scans the standard
//! application folders in the background and adds a disk picker for `.app`
//! bundles outside them. Each bundle's `Info.plist` supplies its bundle ID and
//! display name, so a restore can launch the app by identity.

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, PathPromptOptions};
use walkdir::WalkDir;

use super::{StatusBanner, WorkspacesView};

/// One `.app` bundle found on disk.
#[derive(Clone, Debug)]
pub(super) struct InstalledApp {
    /// `CFBundleDisplayName` / `CFBundleName`, else the folder name.
    pub(super) name: String,
    /// `CFBundleIdentifier`, when the bundle declares one.
    pub(super) bundle_id: Option<String>,
    /// Absolute path to the `.app` bundle.
    pub(super) path: PathBuf,
}

/// Enough depth to reach `/Applications/Utilities/Foo.app` and no deeper:
/// nested `.app` bundles inside another bundle sit below this depth.
const SCAN_MAX_DEPTH: usize = 2;

/// Whether `path` names an application bundle by its extension.
pub(super) fn is_app_bundle(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
}

/// The display name of an `.app` bundle: its file stem.
pub(super) fn app_name(path: &Path) -> String {
    path.file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
}

/// Read the bundle ID and display name from `bundle/Contents/Info.plist`,
/// falling back to the folder name when the plist or a key is missing.
pub(super) fn read_app(path: &Path) -> InstalledApp {
    let info = plist::Value::from_file(path.join("Contents/Info.plist")).ok();
    let dict = info.as_ref().and_then(plist::Value::as_dictionary);
    let string = |key: &str| {
        dict.and_then(|d| d.get(key))
            .and_then(plist::Value::as_string)
            .map(str::to_owned)
            .filter(|s| !s.trim().is_empty())
    };
    InstalledApp {
        name: string("CFBundleDisplayName")
            .or_else(|| string("CFBundleName"))
            .unwrap_or_else(|| app_name(path)),
        bundle_id: string("CFBundleIdentifier"),
        path: path.to_path_buf(),
    }
}

/// Scan `/Applications`, `/System/Applications` and `~/Applications` for
/// `.app` bundles, sorted by name and deduplicated by path.
pub(super) fn scan_installed_apps() -> Vec<InstalledApp> {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(Path::new(&home).join("Applications"));
    }

    let mut apps: Vec<InstalledApp> = Vec::new();
    for root in roots {
        let walker = WalkDir::new(&root)
            .min_depth(1)
            .max_depth(SCAN_MAX_DEPTH)
            .follow_links(false);
        for entry in walker.into_iter().filter_map(Result::ok) {
            let path = entry.path();
            if entry.file_type().is_dir() && is_app_bundle(path) {
                apps.push(read_app(path));
            }
        }
    }
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    apps.dedup_by(|a, b| a.path == b.path);
    apps
}

impl WorkspacesView {
    /// Start the background installed-apps scan if not yet cached, fetching real app icons when done.
    pub(super) fn ensure_installed_apps_loaded(&mut self, cx: &mut Context<Self>) {
        if self.installed_apps.is_none() {
            cx.spawn(async move |this, cx| {
                let apps = cx
                    .background_spawn(async move { scan_installed_apps() })
                    .await;
                let _ = this.update(cx, |view, cx| {
                    let bundle_ids: Vec<String> = apps
                        .iter()
                        .filter_map(|a| a.bundle_id.clone())
                        .collect();
                    view.installed_apps = Some(apps);
                    if !bundle_ids.is_empty() {
                        view.fetch_app_icons(bundle_ids, cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Toggle the `+` Add App popover. The first open starts the background
    /// scan of installed apps.
    pub(super) fn toggle_add_app_menu(&mut self, cx: &mut Context<Self>) {
        let next = !self.show_add_app_menu;
        self.close_popovers();
        self.show_add_app_menu = next;
        if next {
            self.ensure_installed_apps_loaded(cx);
        }
        cx.notify();
    }

    /// Toggle the Edit-mode left App Library drawer and load installed apps on first open.
    pub(super) fn toggle_app_library(&mut self, cx: &mut Context<Self>) {
        self.show_app_library = !self.show_app_library;
        if self.show_app_library {
            self.ensure_installed_apps_loaded(cx);
        }
        cx.notify();
    }

    /// Ask the user for an `.app` bundle and add it like a running app.
    pub(super) fn pick_app_from_disk(cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let picked = receiver
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            let Some(path) = picked else {
                return;
            };
            let _ = this.update(cx, |view, cx| view.add_picked_app(&path, cx));
        })
        .detach();
    }

    /// Validate a picked path and add it through the running-app add path.
    fn add_picked_app(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !is_app_bundle(path) {
            self.status_banner = Some(StatusBanner::NotAppBundle(path.display().to_string()));
            cx.notify();
            return;
        }
        let app = read_app(path);
        self.add_planned_window(
            app.name,
            app.bundle_id,
            Some(app.path.to_string_lossy().into_owned()),
            cx,
        );
    }
}
