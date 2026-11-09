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
        Ok(applications) => installed_from(&applications),
        Err(error) => {
            tracing::warn!(%error, "failed to list apps to pin");
            Vec::new()
        }
    }
}

/// The identifier the switcher matches `application` by: the bundle identifier
/// on macOS, the first one the platform gave elsewhere.
fn installed_from(applications: &[appcatalog::Application]) -> Vec<Installed> {
    let mut installed: Vec<Installed> = applications
        .iter()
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
    installed.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    installed.dedup_by(|a, b| a.id == b.id);
    installed
}

#[cfg(test)]
mod tests {
    use super::Installed;

    fn app(name: &str, id: &str) -> Installed {
        Installed {
            name: name.into(),
            id: id.into(),
        }
    }

    fn ids(apps: &[&str]) -> Vec<String> {
        apps.iter().map(|app| (*app).to_string()).collect()
    }

}
