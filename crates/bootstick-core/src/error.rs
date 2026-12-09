use thiserror::Error;

pub type Result<T> = std::result::Result<T, BootstickError>;

#[derive(Debug, Error)]
pub enum BootstickError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("XML error: {0}")]
    Xml(String),

    #[error("Hardware detection failed: {0}")]
    HardwareDetection(String),

    #[error("Invalid Windows ISO: {0}")]
    IsoInvalid(String),

    #[error("Safety check blocked operation: {0}")]
    UsbSafetyViolation(String),

    #[error("USB operation failed: {0}")]
    UsbOperationFailed(String),

    #[error("Configuration error: {0}")]
    Validation(String),

    #[error("Administrator privileges required: {0}")]
    AdminRequired(String),

    #[error("System command '{command}' failed (exit code {code:?}): {details}")]
    ExternalCommandFailed {
        command: String,
        code: Option<i32>,
        details: String,
    },
}
