//! Background image OCR facade (Apple Vision on macOS, no-op elsewhere).

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "macos"))]
mod other;

use std::sync::mpsc;

use openlogi_core::clipboard::{ClipId, ContentHash};

#[cfg(target_os = "macos")]
use macos as imp;
#[cfg(not(target_os = "macos"))]
use other as imp;

/// One image queued for background OCR.
pub struct OcrJob {
    /// Item identifier.
    pub id: ClipId,
    /// Item content hash at queue time (checked before applying so stale work
    /// cannot overwrite a replaced slot).
    pub content_hash: ContentHash,
    /// PNG or TIFF image bytes.
    pub image_bytes: Vec<u8>,
}

/// Handle to the background OCR worker thread.
pub struct OcrWorker {
    tx: mpsc::Sender<Option<OcrJob>>,
}

impl OcrWorker {
    /// Spawn a background OCR worker that invokes `on_result` whenever text is
    /// recognized.
    pub fn spawn(on_result: impl Fn(ClipId, ContentHash, String) + Send + 'static) -> Option<Self> {
        let (tx, rx) = mpsc::channel::<Option<OcrJob>>();
        std::thread::Builder::new()
            .name("openlogi-clipboard-ocr".into())
            .spawn(move || {
                while let Ok(Some(job)) = rx.recv() {
                    if let Some(text) = recognize_image_text(&job.image_bytes)
                        && !text.trim().is_empty()
                    {
                        on_result(job.id, job.content_hash, text);
                    }
                }
            })
            .ok()?;
        Some(Self { tx })
    }

    /// Submit an OCR job to the background thread.
    pub fn submit(&self, job: OcrJob) {
        let _ = self.tx.send(Some(job));
    }

    /// Ask the worker thread to exit after finishing any in-flight job.
    pub fn shutdown(&self) {
        let _ = self.tx.send(None);
    }
}

/// Recognize text inside `image_bytes` synchronously on the calling thread.
#[must_use]
pub fn recognize_image_text(image_bytes: &[u8]) -> Option<String> {
    imp::recognize_image_text(image_bytes)
}
