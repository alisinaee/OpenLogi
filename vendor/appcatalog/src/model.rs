use std::fmt;
use std::path::PathBuf;

/// The native namespace of an application identity.
///
/// Identity values are canonicalized by the platform backend before they are
/// exposed. Comparisons remain exact and namespace-aware.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum IdentityKind {
    /// A macOS application bundle identifier.
    MacBundleIdentifier,
    /// A freedesktop desktop-file ID, commonly used as a Wayland app ID.
    LinuxDesktopId,
    /// An X11 `WM_CLASS` class value.
    LinuxStartupWmClass,
    /// A compositor-reported Wayland application ID.
    LinuxWaylandAppId,
    /// A lower-cased absolute Windows executable path.
    WindowsExecutablePath,
    /// A lower-cased Windows executable file name.
    WindowsExecutableName,
}

/// One exact, namespace-qualified application identity.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ApplicationIdentity {
    kind: IdentityKind,
    value: String,
}

impl ApplicationIdentity {
    /// Construct an identity that has already been canonicalized for `kind`.
    #[must_use]
    pub fn new(kind: IdentityKind, value: impl Into<String>) -> Self {
        Self {
            kind,
            value: value.into(),
        }
    }

    /// Return this identity's native namespace.
    #[must_use]
    pub const fn kind(&self) -> IdentityKind {
        self.kind
    }

    /// Return the canonical native identity string.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

/// A rendered application icon: tightly packed RGBA8 pixels with straight
/// (non-premultiplied) alpha in the sRGB color space, rows top to bottom.
#[derive(Clone, PartialEq, Eq)]
pub struct IconBitmap {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl IconBitmap {
    /// Wrap pixels a platform backend rendered. `rgba` must hold exactly
    /// `width * height * 4` bytes.
    pub(crate) fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba,
        }
    }

    /// Width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Borrow the pixel data: `width * height * 4` bytes, row-major.
    #[must_use]
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// Consume the bitmap into its pixel data.
    #[must_use]
    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba
    }
}

impl fmt::Debug for IconBitmap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IconBitmap")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("rgba", &format_args!("{} bytes", self.rgba.len()))
            .finish()
    }
}

/// A lazily resolvable application icon.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IconSource {
    /// An icon file on disk, such as a macOS `.icns` file.
    File(PathBuf),
    /// A freedesktop icon-theme name.
    Theme(String),
    /// An executable whose platform resources contain the icon.
    Executable(PathBuf),
    /// An indexed icon resource in a Windows executable or library.
    WindowsResource {
        /// Executable or library containing the resource.
        path: PathBuf,
        /// Resource index from the shortcut registration.
        index: i32,
    },
}

/// One desktop application registered with the operating system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Application {
    /// Human-readable, potentially localized display name.
    pub name: String,
    /// Native identities that may match a runtime foreground observation.
    pub identities: Vec<ApplicationIdentity>,
    /// Executable path when the registration provides one unambiguously.
    pub executable: Option<PathBuf>,
    /// Registration source, such as an app bundle, desktop file, or shortcut.
    pub registration: PathBuf,
    /// Icon metadata, resolved separately from identity discovery.
    pub icon: Option<IconSource>,
}

impl Application {
    /// Return whether this registration matches a foreground observation.
    ///
    /// Windows executable paths take precedence over file-name fallbacks when
    /// both sides provide them, so unrelated applications named `app.exe` do
    /// not match each other.
    #[must_use]
    pub fn matches(&self, foreground: &ForegroundApplication) -> bool {
        let has_registered_path = self
            .identities
            .iter()
            .any(|identity| identity.kind == IdentityKind::WindowsExecutablePath);
        let has_foreground_path = foreground
            .identities
            .iter()
            .any(|identity| identity.kind == IdentityKind::WindowsExecutablePath);
        if has_registered_path && has_foreground_path {
            return self.identities.iter().any(|registered| {
                registered.kind == IdentityKind::WindowsExecutablePath
                    && foreground.identities.contains(registered)
            });
        }

        self.identities
            .iter()
            .any(|identity| foreground.identities.contains(identity))
    }
}

/// A snapshot of the application owning the foreground window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForegroundApplication {
    /// Human-readable display name when the platform reports one.
    pub name: Option<String>,
    /// Native runtime identities. At least one identity is present.
    pub identities: Vec<ApplicationIdentity>,
    /// Owning process identifier when available.
    pub process_id: Option<u32>,
    /// Executable path when available.
    pub executable: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_requires_the_same_namespace_and_value() {
        let application = Application {
            name: "Editor".into(),
            identities: vec![ApplicationIdentity::new(
                IdentityKind::LinuxDesktopId,
                "org.example.Editor",
            )],
            executable: None,
            registration: "editor.desktop".into(),
            icon: None,
        };
        let matching = ForegroundApplication {
            name: None,
            identities: application.identities.clone(),
            process_id: None,
            executable: None,
        };
        let wrong_namespace = ForegroundApplication {
            name: None,
            identities: vec![ApplicationIdentity::new(
                IdentityKind::LinuxStartupWmClass,
                "org.example.Editor",
            )],
            process_id: None,
            executable: None,
        };

        assert!(application.matches(&matching));
        assert!(!application.matches(&wrong_namespace));
    }

    #[test]
    fn windows_path_prevents_ambiguous_file_name_match() {
        let application = Application {
            name: "Editor".into(),
            identities: vec![
                ApplicationIdentity::new(
                    IdentityKind::WindowsExecutablePath,
                    r"c:\tools\editor.exe",
                ),
                ApplicationIdentity::new(IdentityKind::WindowsExecutableName, "editor.exe"),
            ],
            executable: None,
            registration: "editor.lnk".into(),
            icon: None,
        };
        let foreground = ForegroundApplication {
            name: None,
            identities: vec![
                ApplicationIdentity::new(
                    IdentityKind::WindowsExecutablePath,
                    r"d:\other\editor.exe",
                ),
                ApplicationIdentity::new(IdentityKind::WindowsExecutableName, "editor.exe"),
            ],
            process_id: None,
            executable: None,
        };

        assert!(!application.matches(&foreground));
    }
}
