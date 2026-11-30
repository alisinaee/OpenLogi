//! Windows Start Menu discovery and foreground-process observation.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use known_folders::{KnownFolder, get_known_folder_path};
use lnk::{ShellLink, encoding::WINDOWS_1252};
use walkdir::WalkDir;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::{
    Application, ApplicationIdentity, Error, ForegroundApplication, IconSource, IdentityKind,
    Result,
};

const INITIAL_PROCESS_PATH_CAPACITY: usize = 512;
const MAX_PROCESS_PATH_CAPACITY: usize = 32_768;

/// Discover executable shortcuts from the per-user and common Start Menus.
pub(crate) fn applications() -> Result<Vec<Application>> {
    let roots = [KnownFolder::Programs, KnownFolder::CommonPrograms];
    let available_roots: Vec<_> = roots
        .into_iter()
        .filter_map(get_known_folder_path)
        .collect();

    if available_roots.is_empty() {
        return Err(Error::Platform(
            "Windows Start Menu known folders are unavailable".into(),
        ));
    }

    // The user tree is visited first, and `or_insert` preserves its registration
    // when the common tree points at the same executable.
    let mut by_executable = BTreeMap::new();
    for root in available_roots {
        for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
            let registration = entry.path();
            if !entry.file_type().is_file() || !has_extension(registration, "lnk") {
                continue;
            }
            if let Some(application) = application_from_shortcut(registration) {
                let key = application.identities[0].value().to_owned();
                by_executable.entry(key).or_insert(application);
            }
        }
    }

    let mut applications: Vec<_> = by_executable.into_values().collect();
    applications.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.identities.cmp(&right.identities))
            .then_with(|| left.registration.cmp(&right.registration))
    });
    Ok(applications)
}

fn application_from_shortcut(registration: &Path) -> Option<Application> {
    // `lnk` 0.6 uses unchecked assumptions while parsing and resolving malformed
    // files. A third-party Start Menu entry must not be able to panic this API.
    let link = std::panic::catch_unwind(|| ShellLink::open(registration, WINDOWS_1252))
        .ok()?
        .ok()?;
    let target = std::panic::catch_unwind(|| link.link_target()).ok()??;
    let executable =
        std::fs::canonicalize(normalize_target(&target, registration.parent()?)?).ok()?;
    if !has_extension(&executable, "exe") {
        return None;
    }

    let name = link
        .string_data()
        .name_string()
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .map_or_else(|| shortcut_name(registration), str::to_owned);
    let icon = Some(
        explicit_icon(&link, registration.parent()?)
            .unwrap_or_else(|| IconSource::Executable(executable.clone())),
    );

    Some(Application {
        name,
        identities: executable_identities(&executable)?,
        executable: Some(executable),
        registration: registration.to_owned(),
        icon,
    })
}

fn normalize_target(target: &str, shortcut_dir: &Path) -> Option<PathBuf> {
    let expanded = expand_environment(target.trim().trim_matches('"'));
    if expanded.is_empty() {
        return None;
    }
    let path = PathBuf::from(expanded);
    Some(if path.is_absolute() {
        path
    } else {
        shortcut_dir.join(path)
    })
}

fn explicit_icon(link: &ShellLink, shortcut_dir: &Path) -> Option<IconSource> {
    let location = link.string_data().icon_location().as_deref()?;
    icon_from_location(location, shortcut_dir)
}

fn icon_from_location(location: &str, shortcut_dir: &Path) -> Option<IconSource> {
    if let Some((path, index)) = location.rsplit_once(',')
        && let Ok(index) = index.trim().parse()
    {
        return normalize_target(path, shortcut_dir)
            .map(|path| IconSource::WindowsResource { path, index });
    }
    normalize_target(location, shortcut_dir).map(IconSource::File)
}

fn expand_environment(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut remainder = input;
    while let Some(start) = remainder.find('%') {
        output.push_str(&remainder[..start]);
        let after_start = &remainder[start + 1..];
        let Some(end) = after_start.find('%') else {
            output.push_str(&remainder[start..]);
            return output;
        };
        let name = &after_start[..end];
        match std::env::var(name) {
            Ok(value) => output.push_str(&value),
            Err(_) => output.push_str(&remainder[start..start + end + 2]),
        }
        remainder = &after_start[end + 1..];
    }
    output.push_str(remainder);
    output
}

fn executable_identities(path: &Path) -> Option<Vec<ApplicationIdentity>> {
    let full_path = canonical_windows_path(path);
    let file_name = path.file_name()?.to_string_lossy().to_lowercase();
    Some(vec![
        ApplicationIdentity::new(IdentityKind::WindowsExecutablePath, full_path),
        ApplicationIdentity::new(IdentityKind::WindowsExecutableName, file_name),
    ])
}

fn canonical_windows_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_start_matches(r"\\?\")
        .to_lowercase()
}

fn shortcut_name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn has_extension(path: &Path, expected: &str) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
}

/// Observe the executable that owns the current foreground window.
#[expect(
    unsafe_code,
    reason = "calling the Win32 foreground-window and process APIs"
)]
pub(crate) fn foreground_application() -> Result<Option<ForegroundApplication>> {
    // SAFETY: `GetForegroundWindow` takes no arguments and returns either a valid HWND or null.
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return Ok(None);
    }

    let mut process_id = 0;
    // SAFETY: `window` came from Windows and `process_id` is valid writable storage for one u32.
    let thread_id = unsafe { GetWindowThreadProcessId(window, &raw mut process_id) };
    if thread_id == 0 || process_id == 0 {
        return Ok(None);
    }

    // SAFETY: the access mask is valid, inheritance is disabled, and the PID came from Windows.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if process.is_null() {
        return Err(Error::io(
            "open foreground process",
            io::Error::last_os_error(),
        ));
    }
    let process = OwnedHandle(process);
    let executable = query_process_image_name(process.0)?;
    let executable = std::fs::canonicalize(&executable).unwrap_or(executable);
    let name = executable
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned());

    Ok(Some(ForegroundApplication {
        name,
        identities: executable_identities(&executable).ok_or_else(|| {
            Error::Platform("foreground process image has no executable file name".into())
        })?,
        process_id: Some(process_id),
        executable: Some(executable),
    }))
}

/// Executable icon extraction is not implemented yet; every identity reports
/// no renderable icon rather than an error, matching the crate's best-effort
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

#[expect(unsafe_code, reason = "calling QueryFullProcessImageNameW")]
fn query_process_image_name(process: HANDLE) -> Result<PathBuf> {
    let mut capacity = INITIAL_PROCESS_PATH_CAPACITY;
    loop {
        let mut buffer = vec![0_u16; capacity];
        let mut length = u32::try_from(buffer.len()).map_err(|error| {
            Error::Platform(format!("process image buffer is too large: {error}"))
        })?;
        // SAFETY: `process` remains open, and `buffer` exposes `length` writable UTF-16 units.
        let succeeded =
            unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &raw mut length) };
        if succeeded != 0 {
            buffer.truncate(length as usize);
            return Ok(PathBuf::from(OsString::from_wide(&buffer)));
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER.cast_signed())
            || capacity >= MAX_PROCESS_PATH_CAPACITY
        {
            return Err(Error::io("query foreground process image", error));
        }
        capacity = (capacity * 2).min(MAX_PROCESS_PATH_CAPACITY);
    }
}

struct OwnedHandle(HANDLE);

#[expect(unsafe_code, reason = "releasing the owned Win32 process handle")]
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: this non-null handle is returned by `OpenProcess` and is closed exactly once here.
        unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_path_normalizes_case_separators_and_extended_prefix() {
        assert_eq!(
            canonical_windows_path(Path::new(r"\\?\C:\Program Files/App/App.EXE")),
            r"c:\program files\app\app.exe"
        );
    }

    #[test]
    fn identities_include_path_and_file_name() {
        let Some(identities) = executable_identities(Path::new(r"C:\Tools\Editor.EXE")) else {
            panic!("test path has a file name");
        };
        assert_eq!(identities[0].value(), r"c:\tools\editor.exe");
        assert_eq!(identities[1].value(), "editor.exe");
    }

    #[test]
    fn icon_resource_index_is_not_part_of_path() {
        assert_eq!(
            icon_from_location(r"C:\Tools\Editor.exe,12", Path::new(r"C:\Tools")),
            Some(IconSource::WindowsResource {
                path: PathBuf::from(r"C:\Tools\Editor.exe"),
                index: 12,
            })
        );
    }
}
