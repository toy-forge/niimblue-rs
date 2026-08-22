//! Application error type.

use thiserror::Error;

/// Result alias used across the application.
pub type Result<T> = std::result::Result<T, Error>;

/// Unified application error.
#[derive(Debug, Error)]
pub enum Error {
    #[error("printer is not connected")]
    NotConnected,

    #[error("printer transport error: {0}")]
    Transport(String),

    #[error("printer returned an invalid response (command 0x{cmd:02x}): {detail}")]
    InvalidResponse { cmd: u8, detail: String },

    #[error("request timed out (command 0x{cmd:02x})")]
    Timeout { cmd: u8 },

    #[error("printer reported error: {0:?}")]
    Printer(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("HTTP server error: {0}")]
    Server(String),

    #[error("image processing error: {0}")]
    Image(String),

    #[error("font rendering error: {0}")]
    Font(String),

    #[error("internal error: {0}")]
    Internal(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("toml error: {0}")]
    Toml(#[from] toml::de::Error),

    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl From<image::ImageError> for Error {
    fn from(value: image::ImageError) -> Self {
        Error::Image(value.to_string())
    }
}

impl From<uuid::Error> for Error {
    fn from(value: uuid::Error) -> Self {
        Error::Internal(value.to_string())
    }
}
