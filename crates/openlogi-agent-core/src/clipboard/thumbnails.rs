//! Image dimension probing and ephemeral runtime thumbnail cache (`0700` dir,
//! `0600` files, wiped on startup, delete, clear, and shutdown).

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use atomic_write_file::AtomicWriteFile;
use image::ImageReader;
use image::imageops::FilterType;
use openlogi_core::clipboard::{ClipId, ImageSize};

const MAX_THUMBNAIL_HEIGHT: u32 = 200;
const MAX_THUMBNAIL_WIDTH: u32 = 360;

/// Probe width and height from PNG or JPEG image bytes without decoding full
/// pixel buffers when possible.
#[must_use]
pub fn probe_image_size(bytes: &[u8]) -> Option<ImageSize> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    (width > 0 && height > 0).then_some(ImageSize { width, height })
}

/// Ephemeral per-run directory holding downscaled PNG thumbnails and active
/// image previews so the overlay can render via `PathBuf` without sending
/// image bytes across IPC or storing unencrypted files in `data_dir()`.
#[derive(Debug, Clone)]
pub struct EphemeralThumbnailCache {
    dir: PathBuf,
}

impl EphemeralThumbnailCache {
    /// Create (or wipe and recreate) an ephemeral `0700` directory.
    #[must_use]
    pub fn open_fresh(dir: PathBuf) -> Option<Self> {
        let _ = fs::remove_dir_all(&dir);
        create_dir_0700(&dir).ok()?;
        super::store::exclude_from_time_machine(&dir);
        Some(Self { dir })
    }

    /// Default runtime cache location under `openlogi_core::paths::runtime_dir()`.
    #[must_use]
    pub fn open_default() -> Option<Self> {
        let base = openlogi_core::paths::runtime_dir().ok()?;
        Self::open_fresh(base.join("clipboard-thumbs"))
    }

    /// Path of the thumbnail file for `id`, if already written on disk.
    #[must_use]
    pub fn existing_thumbnail(&self, id: ClipId) -> Option<String> {
        let path = self.thumb_path(id);
        path.is_file().then(|| path.to_string_lossy().into_owned())
    }

    /// Decode `image_bytes`, downscale to thumbnail bounds, and atomically
    /// write `thumb-<id>.png` with `0600` permissions.
    #[must_use]
    pub fn write_thumbnail(&self, id: ClipId, image_bytes: &[u8]) -> Option<String> {
        let decoded = ImageReader::new(Cursor::new(image_bytes))
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?;
        let resized =
            if decoded.width() > MAX_THUMBNAIL_WIDTH || decoded.height() > MAX_THUMBNAIL_HEIGHT {
                decoded.thumbnail(MAX_THUMBNAIL_WIDTH, MAX_THUMBNAIL_HEIGHT)
            } else {
                decoded
            };
        let _ = FilterType::Triangle;
        let mut png_bytes = Vec::new();
        resized
            .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .ok()?;
        let path = self.thumb_path(id);
        write_atomic_0600(&path, &png_bytes).ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    /// Materialize the full-resolution PNG image for the preview pane,
    /// returning its `0600` path.
    #[must_use]
    pub fn write_full_preview(&self, id: ClipId, png_bytes: &[u8]) -> Option<String> {
        let path = self.dir.join(format!("preview-{id}.png"));
        write_atomic_0600(&path, png_bytes).ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    /// Remove cached thumbnail and preview files for `ids`.
    pub fn remove_ids(&self, ids: &[ClipId]) {
        for &id in ids {
            let _ = fs::remove_file(self.thumb_path(id));
            let _ = fs::remove_file(self.dir.join(format!("preview-{id}.png")));
        }
    }

    /// Wipe every file in the ephemeral directory.
    pub fn clear_all(&self) {
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Remove the entire ephemeral directory on shutdown.
    pub fn destroy(&self) {
        let _ = fs::remove_dir_all(&self.dir);
    }

    fn thumb_path(&self, id: ClipId) -> PathBuf {
        self.dir.join(format!("thumb-{id}.png"))
    }
}

pub(crate) fn create_dir_0700(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)?;
    }
    Ok(())
}

pub(crate) fn write_atomic_0600(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg_attr(
        not(unix),
        expect(unused_mut, reason = "only unix mutates open options for mode 0600")
    )]
    let mut options = AtomicWriteFile::options();
    #[cfg(unix)]
    {
        use atomic_write_file::unix::OpenOptionsExt as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        options.preserve_mode(false).mode(0o600);
    }
    let mut file = options.open(path)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.commit()
}
