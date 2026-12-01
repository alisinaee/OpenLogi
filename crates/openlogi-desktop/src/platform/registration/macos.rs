//! The macOS implementation: `SMAppService` over `objc2-service-management`,
//! plus the version marker that drives re-registration after an app update.

use super::ServiceStatus;

/// The launchd service label this process manages: its own profile's.
#[must_use]
fn agent_service_label() -> String {
    openlogi_core::paths::Profile::current().agent_service_label()
}

pub(super) fn status() -> ServiceStatus {
    backend::status()
}

/// What [`ensure_registered`] should do, if anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnsureAction {
    /// The service is absent — register it.
    Register,
    /// The service is registered but the registration cannot be used as it
    /// stands — unregister-then-register, the dance Apple requires after an
    /// update and the only way to rebuild a job launchd has dropped.
    Reregister,
}

/// What launchd itself last said about the job, which is the one fact
/// [`ServiceStatus`] cannot carry: `SMAppService` reads the Background Task
/// Management record, not the launchd domain, and the two can disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaunchdJob {
    /// Nothing observed — the ordinary convergence call.
    Unobserved,
    /// Something removed the job (a `launchctl bootout` / `unload`, from a
    /// cleanup tool or by hand) while the record survived it.
    Missing,
    /// launchd kept the job but cannot spawn it (`job state = spawn failed`).
    /// After a rebuild the stored launch constraint no longer matches the
    /// executable, so macOS SIGKILLs it at every login; only re-registering
    /// rebuilds the constraint.
    Rejected,
}

/// The launchd target (`gui/<uid>/<label>`) of this profile's agent service.
#[must_use]
pub fn agent_launchd_target() -> Option<String> {
    use std::os::unix::fs::MetadataExt as _;

    let home = openlogi_core::paths::home_dir().ok()?;
    let uid = std::fs::metadata(home).ok()?.uid();
    Some(format!("gui/{uid}/{}", agent_service_label()))
}

/// `launchctl`'s exit status for "Could not find service": the label is not in
/// the domain at all, as opposed to a job that exists and refused to start.
pub const LAUNCHCTL_SERVICE_NOT_FOUND: i32 = 113;

/// What launchd says about the agent job right now. Only the two decisive
/// answers count — no job under the label (`Could not find service`), or a
/// job it keeps but cannot spawn (`job state = spawn failed`); anything else,
/// including a launchctl failure, reads as [`LaunchdJob::Unobserved`].
fn observe_launchd_job() -> LaunchdJob {
    let Some(target) = agent_launchd_target() else {
        return LaunchdJob::Unobserved;
    };
    let Ok(out) = std::process::Command::new("/bin/launchctl")
        .arg("print")
        .arg(&target)
        .output()
    else {
        return LaunchdJob::Unobserved;
    };
    if out.status.code() == Some(LAUNCHCTL_SERVICE_NOT_FOUND) {
        LaunchdJob::Missing
    } else if out.status.success()
        && String::from_utf8_lossy(&out.stdout).contains("job state = spawn failed")
    {
        LaunchdJob::Rejected
    } else {
        LaunchdJob::Unobserved
    }
}

/// Whether launchd holds the agent job but refuses to spawn it. A missing
/// job, or any launchctl failure, reads as `false` and is handled by the other
/// paths.
#[must_use]
pub fn launchd_job_rejected() -> bool {
    observe_launchd_job() == LaunchdJob::Rejected
}

/// The pure convergence rule behind [`ensure_registered`] and
/// [`reregister_missing_job`] (which is what the tests below pin down).
///
/// - Absent (`NotRegistered`) → register. `NotFound` also attempts it, so a
///   broken bundle surfaces an informative framework error instead of
///   silence.
/// - `Enabled` with a stale version marker → re-register.
/// - `Enabled` with no job left in launchd → re-register: registering again
///   returns `kSMErrorAlreadyRegistered` against the surviving record and
///   submits nothing, so the dance is what puts a startable job back.
/// - `RequiresApproval` → nothing, ever: the user's System Settings choice
///   outranks the update and repair paths too.
fn ensure_action(status: ServiceStatus, stale: bool, job: LaunchdJob) -> Option<EnsureAction> {
    match status {
        ServiceStatus::NotRegistered | ServiceStatus::NotFound => Some(EnsureAction::Register),
        ServiceStatus::Enabled if stale || job != LaunchdJob::Unobserved => {
            Some(EnsureAction::Reregister)
        }
        ServiceStatus::Enabled | ServiceStatus::RequiresApproval => None,
    }
}

pub(super) fn ensure_registered() -> Result<(), String> {
    converge(LaunchdJob::Unobserved)
}

/// Rebuild a registration whose launchd job is gone: the service still reports
/// [`ServiceStatus::Enabled`], so nothing else here would touch it, yet every
/// `launchctl kickstart` answers "Could not find service" and the agent can
/// never be started again.
///
/// # Errors
///
/// The framework's error description, as for [`ensure_registered`].
pub fn reregister_missing_job() -> Result<(), String> {
    converge(LaunchdJob::Missing)
}

/// Apply [`ensure_action`] and record the version that registered, so the next
/// update is recognised as stale.
fn converge(observed: LaunchdJob) -> Result<(), String> {
    // A lost or rejected job is only observable through launchd, and an
    // `Unobserved` caller may not have asked; probe once here so every entry
    // point — the startup convergence included — repairs it the same way.
    let job = if observed == LaunchdJob::Unobserved {
        observe_launchd_job()
    } else {
        observed
    };
    let stale = marker_is_stale(AGENT_MARKER);
    match ensure_action(backend::status(), stale, job) {
        Some(EnsureAction::Register) => {
            backend::register()?;
            tracing::info!("registered the agent service with launchd");
        }
        Some(EnsureAction::Reregister) => {
            backend::unregister()?;
            backend::register()?;
            match job {
                LaunchdJob::Missing => {
                    tracing::info!("re-registered the agent service (launchd had no job for it)");
                }
                LaunchdJob::Rejected => {
                    tracing::info!("re-registered the agent service (launchd could not spawn it)");
                }
                LaunchdJob::Unobserved => {
                    tracing::info!(
                        "re-registered the agent service (app version or location changed)"
                    );
                }
            }
        }
        None => return Ok(()),
    }
    record_marker(AGENT_MARKER);
    Ok(())
}

/// Marker recording which build registered the agent service.
const AGENT_MARKER: &str = "registration-version";
/// Marker recording which build registered the GUI's own login item.
const GUI_LOGIN_ITEM_MARKER: &str = "gui-login-item";

/// The identity a registration is bound to: this build's version *and* the
/// executable's location. Background Task Management resolves both the agent
/// plist and the app login item against the bundle that registered them, so a
/// bundle that moved — or a second checkout of the same version that
/// registered last and was then deleted — leaves a record pointing at a path
/// that no longer exists, and nothing starts at login. The version alone
/// cannot see that.
fn registration_identity() -> String {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|path| path.canonicalize().ok())
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    format!("{}\n{exe}", env!("CARGO_PKG_VERSION"))
}

/// Whether the marker differs from this build's [`registration_identity`]. A
/// missing marker reads as stale, so installs that registered before the
/// marker existed get their one catch-up re-registration.
fn marker_is_stale(name: &str) -> bool {
    marker_path(name)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .is_none_or(|recorded| recorded.trim() != registration_identity())
}

/// Marker file under the data dir.
fn marker_path(name: &str) -> Option<std::path::PathBuf> {
    openlogi_core::paths::data_dir()
        .ok()
        .map(|dir| dir.join(name))
}

fn record_marker(name: &str) {
    let Some(path) = marker_path(name) else {
        return;
    };
    let write = || -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, registration_identity())
    };
    if let Err(error) = write() {
        // Worst case the next launch re-registers once more.
        tracing::warn!(%error, name, "could not record the registration marker");
    }
}

#[expect(
    unsafe_code,
    reason = "plain no-argument ObjC class method via objc2 bindings"
)]
pub(super) fn open_login_items_settings() {
    // SAFETY: plain ObjC class method with no arguments.
    unsafe {
        objc2_service_management::SMAppService::openSystemSettingsLoginItems();
    }
}

/// Converge the GUI app's own login item (`SMAppService.mainAppService`) with
/// `enabled`: register it when on, unregister it when off. An enabled item
/// registered by another build or location is re-registered, so the login
/// item follows the bundle that is actually running. A login item the user
/// switched off under Login Items (`RequiresApproval`) is never re-registered,
/// matching the agent service's rule.
///
/// # Errors
///
/// The framework's error description if register or unregister is refused
/// (for example an unsigned dev bundle).
#[expect(
    unsafe_code,
    reason = "plain ObjC class method and property/method calls via objc2 bindings"
)]
pub fn ensure_gui_login_item(enabled: bool) -> Result<(), String> {
    use objc2_service_management::{SMAppService, SMAppServiceStatus};

    // A bare executable (`target/debug/openlogi-desktop`, a test binary) is its
    // own ad-hoc identity, new on every build: registering it leaves one more
    // "openlogi-desktop" login item per rebuild, each launched at boot.
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if !is_app_bundle_executable(&exe) {
        tracing::debug!(exe = %exe.display(), "not running from an app bundle; leaving login items alone");
        return Ok(());
    }

    // SAFETY: plain ObjC class method with no arguments.
    let service = unsafe { SMAppService::mainAppService() };
    // SAFETY: plain ObjC property read on a handle this process owns.
    let status = unsafe { service.status() };
    let register = || -> Result<(), String> {
        // SAFETY: plain ObjC method on a handle this process owns; the error
        // is converted to an owned string before it is dropped.
        unsafe { service.registerAndReturnError() }
            .map_err(|e| e.localizedDescription().to_string())?;
        record_marker(GUI_LOGIN_ITEM_MARKER);
        Ok(())
    };
    let unregister = || -> Result<(), String> {
        // SAFETY: as above.
        unsafe { service.unregisterAndReturnError() }
            .map_err(|e| e.localizedDescription().to_string())
    };
    if !enabled {
        if status == SMAppServiceStatus::Enabled {
            unregister()?;
            tracing::info!("removed OpenLogi's login item");
        }
        return Ok(());
    }
    match status {
        SMAppServiceStatus::RequiresApproval => {}
        SMAppServiceStatus::Enabled => {
            if marker_is_stale(GUI_LOGIN_ITEM_MARKER) {
                unregister()?;
                register()?;
                tracing::info!("re-registered OpenLogi's login item (app moved or updated)");
            }
        }
        _ => {
            register()?;
            tracing::info!("registered OpenLogi as a login item");
        }
    }
    Ok(())
}

/// Whether `exe` is an app bundle's main executable (`…/X.app/Contents/MacOS/x`),
/// the only shape whose login item stays the same across rebuilds.
fn is_app_bundle_executable(exe: &std::path::Path) -> bool {
    let mut dirs = exe.ancestors().skip(1).map(std::path::Path::file_name);
    matches!(
        (dirs.next(), dirs.next(), dirs.next()),
        (Some(Some(macos)), Some(Some(contents)), Some(Some(bundle)))
            if macos == "MacOS"
                && contents == "Contents"
                && std::path::Path::new(bundle)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
    )
}

/// The raw `SMAppService` calls, one place per operation, with the benign
/// already-converged error code forgiven where it means success.
mod backend {
    use objc2::rc::Retained;
    use objc2_foundation::{NSError, NSString};
    use objc2_service_management::SMAppService;

    use super::{ServiceStatus, agent_service_label};

    /// The domain `SMAppService` reports its errors in.
    ///
    /// Spelled out on purpose. The framework has used this string since
    /// macOS 13 but exports it as the `SMAppServiceErrorDomain` symbol only
    /// from macOS 15, and a binary that imports that symbol is refused by
    /// dyld on 13 and 14 before `main` runs (#1279). Rust has no availability
    /// checking to catch that, so the constant must never be linked here.
    const ERROR_DOMAIN: &str = "SMAppServiceErrorDomain";

    /// Recognize `SMAppService` errors without importing its macOS 15-only
    /// error-domain symbol.
    pub(super) trait SmAppServiceErrorExt {
        /// Match both the framework's domain and `expected`: the same small
        /// integers mean something else as POSIX or OSStatus codes.
        fn is_sm_app_service_error(&self, expected: core::ffi::c_uint) -> bool;
    }

    impl SmAppServiceErrorExt for NSError {
        fn is_sm_app_service_error(&self, expected: core::ffi::c_uint) -> bool {
            self.domain().to_string() == ERROR_DOMAIN
                && isize::try_from(expected).is_ok_and(|expected| self.code() == expected)
        }
    }

    /// The framework handle for the agent service's embedded plist.
    #[expect(unsafe_code, reason = "plain ObjC class method via objc2 bindings")]
    fn service() -> Retained<SMAppService> {
        let plist_name = NSString::from_str(&format!("{}.plist", agent_service_label()));
        // SAFETY: plain ObjC class method; the name is a valid NSString.
        unsafe { SMAppService::agentServiceWithPlistName(&plist_name) }
    }

    #[expect(unsafe_code, reason = "plain ObjC property read via objc2 bindings")]
    pub(super) fn status() -> ServiceStatus {
        use objc2_service_management::SMAppServiceStatus;
        // SAFETY: plain ObjC property read on a handle this process owns.
        let status = unsafe { service().status() };
        match status {
            SMAppServiceStatus::Enabled => ServiceStatus::Enabled,
            SMAppServiceStatus::RequiresApproval => ServiceStatus::RequiresApproval,
            SMAppServiceStatus::NotFound => ServiceStatus::NotFound,
            // NotRegistered, and any future framework value: nothing is
            // registered that we could rely on.
            _ => ServiceStatus::NotRegistered,
        }
    }

    /// Register the service; an existing registration is success.
    #[expect(unsafe_code, reason = "plain ObjC call via objc2 bindings")]
    pub(super) fn register() -> Result<(), String> {
        use objc2_service_management::kSMErrorAlreadyRegistered;
        // SAFETY: plain ObjC call; the returned NSError is a managed
        // `Retained`.
        let result = unsafe { service().registerAndReturnError() };
        forgive(result, kSMErrorAlreadyRegistered)
    }

    /// Unregister the service; an absent registration is success.
    #[expect(unsafe_code, reason = "plain ObjC call via objc2 bindings")]
    pub(super) fn unregister() -> Result<(), String> {
        use objc2_service_management::kSMErrorJobNotFound;
        // SAFETY: plain ObjC call; the returned NSError is a managed
        // `Retained`.
        let result = unsafe { service().unregisterAndReturnError() };
        forgive(result, kSMErrorJobNotFound)
    }

    /// Treat exactly one framework error code — the "already in the desired
    /// state" one for the operation — as success. Matched by the framework's
    /// own constants, never bare ints.
    fn forgive(
        result: Result<(), Retained<NSError>>,
        benign: core::ffi::c_uint,
    ) -> Result<(), String> {
        result.or_else(|error| {
            if error.is_sm_app_service_error(benign) {
                Ok(())
            } else {
                Err(error.localizedDescription().to_string())
            }
        })
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn only_a_bundle_executable_may_own_the_login_item() {
        use std::path::Path;
        assert!(super::is_app_bundle_executable(Path::new(
            "/Users/u/openlogi/target/dev/OpenLogi.app/Contents/MacOS/openlogi-desktop"
        )));
        assert!(super::is_app_bundle_executable(Path::new(
            "/Applications/OpenLogi.app/Contents/MacOS/openlogi-desktop"
        )));
        assert!(!super::is_app_bundle_executable(Path::new(
            "/Users/u/openlogi/target/debug/openlogi-desktop"
        )));
        assert!(!super::is_app_bundle_executable(Path::new(
            "/Users/u/openlogi/target/debug/deps/openlogi_desktop-37387ca7921512eb"
        )));
        assert!(!super::is_app_bundle_executable(Path::new(
            "/tmp/Contents/MacOS/openlogi-desktop"
        )));
    }
    use super::*;

    #[test]
    fn an_absent_service_is_registered() {
        assert_eq!(
            ensure_action(ServiceStatus::NotRegistered, false, LaunchdJob::Unobserved),
            Some(EnsureAction::Register)
        );
        // A fresh install has no marker, which reads as stale — that must
        // still be a plain register, not an unregister dance.
        assert_eq!(
            ensure_action(ServiceStatus::NotRegistered, true, LaunchdJob::Unobserved),
            Some(EnsureAction::Register)
        );
        // Nothing to unregister when the record is gone too, however the
        // caller learned that launchd has no job.
        assert_eq!(
            ensure_action(ServiceStatus::NotRegistered, false, LaunchdJob::Missing),
            Some(EnsureAction::Register)
        );
    }

    #[test]
    fn a_missing_plist_still_attempts_registration() {
        // NotFound means a broken or bare bundle; attempting the register
        // surfaces an informative framework error instead of silence.
        assert_eq!(
            ensure_action(ServiceStatus::NotFound, false, LaunchdJob::Unobserved),
            Some(EnsureAction::Register)
        );
    }

    #[test]
    fn a_current_registration_is_left_alone() {
        assert_eq!(
            ensure_action(ServiceStatus::Enabled, false, LaunchdJob::Unobserved),
            None
        );
    }

    #[test]
    fn an_update_reregisters() {
        assert_eq!(
            ensure_action(ServiceStatus::Enabled, true, LaunchdJob::Unobserved),
            Some(EnsureAction::Reregister)
        );
    }

    #[test]
    fn a_job_launchd_lost_is_reregistered() {
        // The record outlived its launchd job (a `bootout` / `unload` from a
        // cleanup tool or by hand). The version marker is current, so nothing
        // else here would act — and registering again would return
        // `kSMErrorAlreadyRegistered` without submitting a job, leaving every
        // kickstart to answer "Could not find service".
        assert_eq!(
            ensure_action(ServiceStatus::Enabled, false, LaunchdJob::Missing),
            Some(EnsureAction::Reregister)
        );
    }

    #[test]
    fn a_job_launchd_cannot_spawn_is_reregistered() {
        // The stored launch constraint went stale after a rebuild: the record
        // is healthy and the version marker is current, yet every spawn is
        // SIGKILLed at login. Only re-registering rebuilds the constraint.
        assert_eq!(
            ensure_action(ServiceStatus::Enabled, false, LaunchdJob::Rejected),
            Some(EnsureAction::Reregister)
        );
    }

    #[test]
    fn a_system_settings_disable_is_never_overridden() {
        // Not on a normal launch, not by the update path, and not by the
        // repair either: the user's Login Items choice outranks all three.
        assert_eq!(
            ensure_action(
                ServiceStatus::RequiresApproval,
                false,
                LaunchdJob::Unobserved
            ),
            None
        );
        assert_eq!(
            ensure_action(
                ServiceStatus::RequiresApproval,
                true,
                LaunchdJob::Unobserved
            ),
            None
        );
        assert_eq!(
            ensure_action(ServiceStatus::RequiresApproval, false, LaunchdJob::Missing),
            None
        );
    }

    #[test]
    fn only_the_frameworks_own_error_domain_and_code_match() {
        use objc2_foundation::{NSError, NSString};
        use objc2_service_management::{kSMErrorAlreadyRegistered, kSMErrorJobNotFound};

        use super::backend::SmAppServiceErrorExt;

        for (domain, code, expected, matches) in [
            (
                "SMAppServiceErrorDomain",
                12,
                kSMErrorAlreadyRegistered,
                true,
            ),
            ("SMAppServiceErrorDomain", 6, kSMErrorJobNotFound, true),
            // The other operation's benign code is a real failure for this one.
            ("SMAppServiceErrorDomain", 12, kSMErrorJobNotFound, false),
            (
                "SMAppServiceErrorDomain",
                6,
                kSMErrorAlreadyRegistered,
                false,
            ),
            // ENOMEM is 12 too; POSIX/OSStatus errors must never match.
            ("NSPOSIXErrorDomain", 12, kSMErrorAlreadyRegistered, false),
            ("NSOSStatusErrorDomain", 6, kSMErrorJobNotFound, false),
            (
                "SMAppServiceErrorDomain",
                -1,
                kSMErrorAlreadyRegistered,
                false,
            ),
        ] {
            let error = NSError::new(code, &NSString::from_str(domain));
            assert_eq!(
                error.is_sm_app_service_error(expected),
                matches,
                "domain={domain}, code={code}, expected={expected}"
            );
        }
    }
}
