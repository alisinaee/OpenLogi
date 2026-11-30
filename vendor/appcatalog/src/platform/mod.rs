#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub(crate) use linux::{application_icon, applications, foreground_application};
#[cfg(target_os = "macos")]
pub(crate) use macos::{application_icon, applications, foreground_application};
#[cfg(target_os = "windows")]
pub(crate) use windows::{application_icon, applications, foreground_application};

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) fn applications() -> crate::Result<Vec<crate::Application>> {
    Err(crate::Error::UnsupportedPlatform(std::env::consts::OS))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) fn foreground_application() -> crate::Result<Option<crate::ForegroundApplication>> {
    Err(crate::Error::UnsupportedPlatform(std::env::consts::OS))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) fn application_icon(
    _identity: &crate::ApplicationIdentity,
    _size: u32,
) -> crate::Result<Option<crate::IconBitmap>> {
    Err(crate::Error::UnsupportedPlatform(std::env::consts::OS))
}
