//! Unified error type and `Result` alias for `bootstick-core`.

use thiserror::Error;

/// Crate-wide `Result` alias using [`BootstickError`].
pub type Result<T> = std::result::Result<T, BootstickError>;

/// Errors returned by Bootstick core operations (ISO inspection, USB creation,
/// unattend generation, and system command execution).
#[derive(Debug, Error)]
pub enum BootstickError {
    /// Filesystem or Windows I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization or deserialization failure.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// XML parsing or generation failure.
    #[error("XML error: {0}")]
    Xml(String),
    /// The selected Windows ISO is missing required files or has an invalid layout.
    #[error("Invalid Windows ISO: {0}")]
    IsoInvalid(String),
    /// A safety guard blocked a destructive operation against a protected or non-USB disk.
    #[error("Safety check blocked operation: {0}")]
    UsbSafetyViolation(String),
    /// A USB preparation, partitioning, copy, or verification step failed or was cancelled.
    #[error("USB operation failed: {0}")]
    UsbOperationFailed(String),
    /// Invalid user configuration or request parameters.
    #[error("Configuration error: {0}")]
    Validation(String),
    /// Operation requires an elevated (Administrator) process token.
    #[error("Administrator privileges required: {0}")]
    AdminRequired(String),
    /// An external system tool (e.g. PowerShell, DISM, Robocopy) exited with an error or timed out.
    #[error("System command '{command}' failed (exit code {code:?}): {details}")]
    ExternalCommandFailed {
        command: String,
        code: Option<i32>,
        details: String,
    },
}
