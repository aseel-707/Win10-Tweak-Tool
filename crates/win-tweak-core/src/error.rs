use thiserror::Error;

#[derive(Error, Debug)]
pub enum TweakError {
    #[error("Registry error: {0}")]
    Registry(String),

    #[error("Service error: {0}")]
    Service(String),

    #[error("Power policy error: {0}")]
    Power(String),

    #[error("BCD error: {0}")]
    Bcd(String),

    #[error("Transaction/Journal error: {0}")]
    Journal(String),

    #[error("Catalog error: {0}")]
    Catalog(String),

    #[error("Profile error: {0}")]
    Profile(String),

    #[error("Safety/Sanitization error: {0}")]
    Safety(String),

    #[error("Hardware error: {0}")]
    Hardware(String),

    #[error("Debloat error: {0}")]
    Debloat(String),

    #[error("Network error: {0}")]
    Network(String),

    #[error("Restore point error: {0}")]
    RestorePoint(String),

    #[error("System command error: {0}")]
    System(String),

    #[error("Insufficient permissions: Administrator role required")]
    AccessDenied,

    #[error("Post-write read-back failed ({cause:?}) on {target}: {detail}")]
    WriteBlocked {
        cause: crate::models::WriteBlockCause,
        target: String,
        detail: String,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, TweakError>;
