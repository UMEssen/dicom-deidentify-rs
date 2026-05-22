use thiserror::Error;

/// Errors that can occur while loading the profile table or de-identifying an object.
#[derive(Debug, Error)]
pub enum DeidentifyError {
    #[error("failed to parse the embedded confidentiality profile table: {0}")]
    Profile(#[from] serde_json::Error),

    #[error("malformed tag pattern in profile table: {0:?}")]
    BadTagPattern(String),

    #[error("DICOM access error: {0}")]
    Dicom(String),
}

pub type Result<T> = std::result::Result<T, DeidentifyError>;
