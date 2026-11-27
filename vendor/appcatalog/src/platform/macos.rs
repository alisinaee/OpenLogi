use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};

use objc2::AnyThread as _;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSCompositingOperation, NSDeviceRGBColorSpace,
    NSGraphicsContext, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use plist::{Dictionary, Value};
use walkdir::WalkDir;

use crate::{
    Application, ApplicationIdentity, ForegroundApplication, IconBitmap, IconSource, IdentityKind,
    Result,
};

const SYSTEM_APPLICATION_DIRS: &[&str] = &[
    "/Applications",
    "/System/Applications",
    "/System/Library/CoreServices",
    "/Network/Applications",
];

#[expect(
    clippy::unnecessary_wraps,
    reason = "all platform backends share the public fallible API"
)]
pub(crate) fn applications() -> Result<Vec<Application>> {
    let mut registrations = BTreeMap::new();

    for directory in SYSTEM_APPLICATION_DIRS {
        discover_in(Path::new(directory), &mut registrations);
    }

    // Scanning the user directory last intentionally gives its Launch Services
    // registration precedence over a system registration with the same bundle ID.
    if let Some(home) = env::var_os("HOME") {
        discover_in(
            &PathBuf::from(home).join("Applications"),
            &mut registrations,
        );
    }

    let mut applications: Vec<_> = registrations.into_values().collect();
    applications.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.identities.cmp(&right.identities))
            .then_with(|| left.registration.cmp(&right.registration))
    });
    Ok(applications)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "all platform backends share the public fallible API"
)]
pub(crate) fn foreground_application() -> Result<Option<ForegroundApplication>> {
    Ok(autoreleasepool(|_| {
        let running = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        let bundle_identifier = running.bundleIdentifier()?.to_string();
        if bundle_identifier.trim().is_empty() {
            return None;
        }

        let executable = running
            .executableURL()
            .and_then(|url| url.path())
            .map(|path| PathBuf::from(path.to_string()));
        let process_id = u32::try_from(running.processIdentifier()).ok();

        Some(ForegroundApplication {
            name: running.localizedName().map(|name| name.to_string()),
            identities: vec![ApplicationIdentity::new(
                IdentityKind::MacBundleIdentifier,
                bundle_identifier,
            )],
            process_id,
            executable,
        })
    }))
}

/// Render the Finder icon for a bundle identifier at `size` × `size` pixels.
///
/// The redraw into a small offscreen bitmap is the point: the `NSImage` that
/// Launch Services hands back carries renditions up to 1024 px, and
/// rasterizing those wholesale costs two to three orders of magnitude more
/// time and bytes than any list UI can ever show. `AppKit`'s icon machinery is
/// documented thread-safe for locally-held images, and the function keeps its
/// own autorelease pool, so callers may run it off the main thread.
#[expect(
    unsafe_code,
    reason = "AppKit marks offscreen-bitmap allocation unsafe for its untyped parameters, and the rendered pixels are read back through a raw pointer"
)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "all platform backends share the public fallible API"
)]
pub(crate) fn application_icon(
    identity: &ApplicationIdentity,
    size: u32,
) -> Result<Option<IconBitmap>> {
    if identity.kind() != IdentityKind::MacBundleIdentifier {
        return Ok(None);
    }
    let Ok(edge @ 1..) = isize::try_from(size) else {
        return Ok(None);
    };

    Ok(autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace();
        let identifier = NSString::from_str(identity.value());
        let application = workspace.URLForApplicationWithBundleIdentifier(&identifier)?;
        let path = application.path()?;
        let icon = workspace.iconForFile(&path);

        // SAFETY: null data planes ask AppKit to allocate the pixel buffer
        // itself, sized by the self-consistent 8-bit RGBA layout.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                edge,
                edge,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                0,
                0,
            )?
        };
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        icon.drawInRect_fromRect_operation_fraction(
            NSRect::new(
                NSPoint::new(0., 0.),
                NSSize::new(f64::from(size), f64::from(size)),
            ),
            NSRect::ZERO,
            NSCompositingOperation::SourceOver,
            1.0,
        );
        NSGraphicsContext::restoreGraphicsState_class();

        // The requested layout is the init call's: meshed (not planar)
        // 8-bit RGBA with alpha last and — the only alpha mode CoreGraphics
        // can draw into — premultiplied. Anything else here means AppKit
        // changed the deal, and a miss beats decoding garbage.
        let unexpected = NSBitmapFormat::AlphaFirst
            | NSBitmapFormat::AlphaNonpremultiplied
            | NSBitmapFormat::FloatingPointSamples;
        if bitmap.bitmapFormat().intersects(unexpected) {
            return None;
        }

        let pixel_edge = usize::try_from(size).ok()?;
        let row_bytes = pixel_edge.checked_mul(4)?;
        let source_stride = usize::try_from(bitmap.bytesPerRow()).ok()?;
        let source = bitmap.bitmapData();
        if source.is_null() || source_stride < row_bytes {
            return None;
        }
        let mut rgba = vec![0_u8; row_bytes.checked_mul(pixel_edge)?];
        for (row, target) in rgba.chunks_exact_mut(row_bytes).enumerate() {
            // SAFETY: `source` points at the rep's meshed pixel buffer of
            // `bytesPerRow * pixelsHigh` bytes, `row < pixelsHigh`, and each
            // row holds at least `row_bytes` valid bytes; the buffer is owned
            // by `bitmap`, which outlives this loop.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    source.add(row.checked_mul(source_stride)?),
                    target.as_mut_ptr(),
                    row_bytes,
                );
            }
        }
        unpremultiply(&mut rgba);
        Some(IconBitmap::new(size, size, rgba))
    }))
}

/// Convert premultiplied RGBA to the straight-alpha [`IconBitmap`] contract.
fn unpremultiply(rgba: &mut [u8]) {
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    for pixel in pixels {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 || alpha == 255 {
            continue;
        }
        for channel in &mut pixel[..3] {
            *channel =
                u8::try_from((u32::from(*channel) * 255 + alpha / 2) / alpha).unwrap_or(u8::MAX);
        }
    }
}

fn discover_in(directory: &Path, registrations: &mut BTreeMap<String, Application>) {
    if !directory.is_dir() {
        return;
    }

    let mut walker = WalkDir::new(directory)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter();

    while let Some(entry) = walker.next() {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        if is_app_bundle(path) {
            if let Some((bundle_identifier, application)) = parse_bundle(path) {
                registrations.insert(bundle_identifier, application);
            }
            // A bundle is one registration. Its Contents directory can contain
            // helper bundles that should not be exposed as top-level apps.
            // The walker never enters a symlinked bundle, so skipping there would
            // abandon the folder it sits in and every app after it.
            if entry.file_type().is_dir() {
                walker.skip_current_dir();
            }
        }
    }
}

fn is_app_bundle(path: &Path) -> bool {
    path.is_dir()
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
}

fn parse_bundle(bundle: &Path) -> Option<(String, Application)> {
    let dictionary = Value::from_file(bundle.join("Contents/Info.plist"))
        .ok()?
        .into_dictionary()?;
    parse_bundle_dictionary(bundle, &dictionary)
}

fn parse_bundle_dictionary(
    bundle: &Path,
    dictionary: &Dictionary,
) -> Option<(String, Application)> {
    let bundle_identifier = nonempty_string(dictionary, "CFBundleIdentifier")?.to_owned();
    let name = nonempty_string(dictionary, "CFBundleDisplayName")
        .or_else(|| nonempty_string(dictionary, "CFBundleName"))
        .map_or_else(
            || bundle.file_stem()?.to_str().map(str::to_owned),
            |name| Some(name.to_owned()),
        )?;
    let executable = nonempty_string(dictionary, "CFBundleExecutable")
        .map(|name| bundle.join("Contents/MacOS").join(name));
    let icon = nonempty_string(dictionary, "CFBundleIconFile").map(|name| {
        let mut path = bundle.join("Contents/Resources").join(name);
        if path.extension().is_none() {
            path.set_extension("icns");
        }
        IconSource::File(path)
    });

    let application = Application {
        name,
        identities: vec![ApplicationIdentity::new(
            IdentityKind::MacBundleIdentifier,
            bundle_identifier.clone(),
        )],
        executable,
        registration: bundle.to_owned(),
        icon,
    };
    Some((bundle_identifier, application))
}

fn nonempty_string<'a>(dictionary: &'a Dictionary, key: &str) -> Option<&'a str> {
    dictionary
        .get(key)?
        .as_string()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dictionary(entries: &[(&str, &str)]) -> Dictionary {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), Value::String((*value).to_owned())))
            .collect()
    }

    #[test]
    fn parses_bundle_metadata() {
        let bundle = Path::new("/Applications/Editor.app");
        let info = dictionary(&[
            ("CFBundleIdentifier", "org.example.Editor"),
            ("CFBundleDisplayName", "Example Editor"),
            ("CFBundleExecutable", "Editor"),
            ("CFBundleIconFile", "EditorIcon"),
        ]);

        let Some((identifier, application)) = parse_bundle_dictionary(bundle, &info) else {
            panic!("valid bundle metadata should parse");
        };

        assert_eq!(identifier, "org.example.Editor");
        assert_eq!(application.name, "Example Editor");
        assert_eq!(
            application.executable.as_deref(),
            Some(Path::new("/Applications/Editor.app/Contents/MacOS/Editor"))
        );
        assert_eq!(
            application.icon,
            Some(IconSource::File(PathBuf::from(
                "/Applications/Editor.app/Contents/Resources/EditorIcon.icns"
            )))
        );
    }

    #[test]
    fn a_symlinked_bundle_does_not_hide_the_apps_after_it() {
        let root = env::temp_dir().join(format!("appcatalog-symlink-{}", std::process::id()));
        let folder = root.join("Applications");
        for name in ["Real", "Zed"] {
            let contents = folder.join(format!("{name}.app/Contents"));
            std::fs::create_dir_all(&contents).unwrap();
            let info = dictionary(&[("CFBundleIdentifier", name), ("CFBundleName", name)]);
            Value::Dictionary(info)
                .to_file_xml(contents.join("Info.plist"))
                .unwrap();
        }
        std::os::unix::fs::symlink(folder.join("Real.app"), folder.join("Link.app")).unwrap();

        let mut found = BTreeMap::new();
        discover_in(&folder, &mut found);
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(found.into_keys().collect::<Vec<_>>(), ["Real", "Zed"]);
    }

    #[test]
    fn rejects_missing_or_empty_bundle_identifiers() {
        let bundle = Path::new("/Applications/Broken.app");
        assert!(parse_bundle_dictionary(bundle, &Dictionary::new()).is_none());
        assert!(
            parse_bundle_dictionary(bundle, &dictionary(&[("CFBundleIdentifier", " ")])).is_none()
        );
    }

    #[test]
    fn later_registration_wins_deduplication() {
        let Some(system) = parse_bundle_dictionary(
            Path::new("/Applications/Editor.app"),
            &dictionary(&[("CFBundleIdentifier", "org.example.Editor")]),
        ) else {
            panic!("system fixture should parse");
        };
        let Some(user) = parse_bundle_dictionary(
            Path::new("/Users/me/Applications/Editor.app"),
            &dictionary(&[("CFBundleIdentifier", "org.example.Editor")]),
        ) else {
            panic!("user fixture should parse");
        };
        let mut registrations = BTreeMap::new();

        registrations.insert(system.0, system.1);
        registrations.insert(user.0, user.1);

        assert_eq!(
            registrations["org.example.Editor"].registration,
            Path::new("/Users/me/Applications/Editor.app")
        );
    }

    #[test]
    fn renders_a_small_bitmap_for_an_installed_bundle() {
        let identity =
            ApplicationIdentity::new(IdentityKind::MacBundleIdentifier, "com.apple.finder");

        let Ok(Some(icon)) = application_icon(&identity, 64) else {
            panic!("Finder is installed on every macOS host");
        };

        assert_eq!((icon.width(), icon.height()), (64, 64));
        assert_eq!(icon.rgba().len(), 64 * 64 * 4);
        let (pixels, _) = icon.rgba().as_chunks::<4>();
        assert!(
            pixels.iter().any(|pixel| pixel[3] == u8::MAX),
            "an app icon has opaque content"
        );
        assert!(
            pixels.iter().any(|pixel| pixel[3] == 0),
            "an app icon tile has transparent corners"
        );
    }

    #[test]
    fn foreign_namespace_renders_no_macos_icon() {
        let identity = ApplicationIdentity::new(IdentityKind::LinuxDesktopId, "org.example.Editor");
        let Ok(icon) = application_icon(&identity, 64) else {
            panic!("a foreign namespace is a miss, not a failure");
        };
        assert_eq!(icon, None);
    }

    #[test]
    fn unpremultiplication_restores_straight_alpha() {
        let mut rgba = vec![128, 64, 0, 128, 10, 20, 30, 0, 250, 250, 250, 255];

        unpremultiply(&mut rgba);

        assert_eq!(
            rgba,
            vec![255, 128, 0, 128, 10, 20, 30, 0, 250, 250, 250, 255]
        );
    }
}
