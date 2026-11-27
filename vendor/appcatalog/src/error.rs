use std::io;

/// An application discovery or foreground-observation failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The operating system is not supported by this build.
    #[error("appcatalog does not support {0}")]
    UnsupportedPlatform(&'static str),
    /// A required operating-system resource could not be read.
    #[error("{context}: {source}")]
    Io {
        /// The operation that failed.
        context: &'static str,
        /// The underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// A native platform API reported a failure.
    #[error("{0}")]
    Platform(String),
}

impl Error {
    #[cfg(target_os = "windows")]
    pub(crate) fn io(context: &'static str, source: io::Error) -> Self {
        Self::Io { context, source }
    }
}

/// Result type returned by `appcatalog` operations.
pub type Result<T> = std::result::Result<T, Error>;
