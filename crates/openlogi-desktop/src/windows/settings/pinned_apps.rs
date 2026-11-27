//! The installed apps the app switcher can pin: discovery, the search
//! suggestions, and the identifier each app is matched by. The switcher's
//! editor draws the pinned row (see `app_switcher_rows`).

use appcatalog::{ApplicationIdentity, IdentityKind};

/// One installed application: display name and the identifier the switcher
/// matches on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Installed {
    pub(crate) name: String,
    pub(crate) id: String,
}

/// The installed applications, listed on the background executor. Empty when
/// the platform cannot list them (the failure is logged).
pub(crate) async fn discover_installed(cx: &gpui::AsyncApp) -> Vec<Installed> {
    let found = cx
        .background_executor()
        .spawn(async { appcatalog::applications() })
        .await;
    match found {
        Ok(applications) => {
            let mut installed = installed_from(&applications);
            // OpenLogi itself may run from outside the application folders.
            if let Some(own) = std::env::current_exe()
                .ok()
                .and_then(|executable| openlogi_core::brand::own_app(&executable))
                && installed.iter().all(|app| app.id != own.id)
            {
                installed.push(Installed {
                    name: own.name,
                    id: own.id,
                });
                installed.sort_by_key(|app| app.name.to_lowercase());
            }
            installed
        }
        Err(error) => {
            tracing::warn!(%error, "failed to list apps to pin");
            Vec::new()
        }
    }
}

/// Whether `application` is an internal macOS system helper (CoreServices
/// forwarders, embedded `.app/Contents/` helpers) rather than a user-facing app.
fn is_internal_helper(application: &appcatalog::Application) -> bool {
    let path = application.registration.to_string_lossy();
    // Keep Finder, which lives inside CoreServices, and hide internal helpers there.
    if path.starts_with("/System/Library/CoreServices/")
        && !path.ends_with("/Finder.app")
        && !path.contains("/Finder.app/")
    {
        return true;
    }
    // Nested helper bundles inside another `.app/Contents/` (e.g. login items, XPC helpers).
    if let Some(idx) = path.find(".app/Contents/") {
        return idx < path.len();
    }
    false
}

/// The identifier the switcher matches `application` by: the bundle identifier
/// on macOS, the first one the platform gave elsewhere.
fn installed_from(applications: &[appcatalog::Application]) -> Vec<Installed> {
    let mut installed: Vec<Installed> = applications
        .iter()
        .filter(|application| !is_internal_helper(application))
        .filter_map(|application| {
            let identity = application
                .identities
                .iter()
                .find(|identity| identity.kind() == IdentityKind::MacBundleIdentifier)
                .or_else(|| application.identities.first())
                .map(ApplicationIdentity::value)?;
            Some(Installed {
                name: application.name.clone(),
                id: identity.to_string(),
            })
        })
        .collect();
    installed.sort_by_key(|app| app.name.to_lowercase());
    installed.dedup_by(|a, b| a.id == b.id);
    installed
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use appcatalog::{Application, ApplicationIdentity, IdentityKind};

    use super::installed_from;

    fn entry(name: &str, id: &str, registration: &str) -> Application {
        Application {
            name: name.into(),
            identities: vec![ApplicationIdentity::new(
                IdentityKind::MacBundleIdentifier,
                id,
            )],
            executable: None,
            registration: PathBuf::from(registration),
            icon: None,
        }
    }

    #[test]
    fn installed_from_hides_core_services_helpers_but_keeps_finder_and_apps() {
        let apps = installed_from(&[
            entry("Arc", "company.thebrowser.Browser", "/Applications/Arc.app"),
            entry(
                "Finder",
                "com.apple.finder",
                "/System/Library/CoreServices/Finder.app",
            ),
            entry(
                "AddressBookUrlForwarder",
                "com.apple.AddressBook.UrlForwarder",
                "/System/Library/CoreServices/AddressBookUrlForwarder.app",
            ),
            entry(
                "Helper",
                "com.example.helper",
                "/Applications/Arc.app/Contents/Library/LoginItems/Helper.app",
            ),
        ]);
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Arc", "Finder"]);
    }
}
