use std::fmt;

use crate::types::{ErrorCode, ProvisionErrorCode};

/// Failure of a split, benchmark or cache operation, with the stable code the UI branches on.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitError {
    pub code: ErrorCode,
    pub message: String,
}

impl SplitError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub fn cancelled() -> Self {
        Self::new(ErrorCode::Cancelled, "cancelled")
    }

    pub fn cache_io(context: &str, error: impl fmt::Display) -> Self {
        Self::new(ErrorCode::CacheIoFailed, format!("{context}: {error}"))
    }
}

impl fmt::Display for SplitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SplitError {}

/// Failure of a provisioning operation, with the stable code the UI branches on.
#[derive(Debug, Clone, PartialEq)]
pub struct ProvisionError {
    pub code: ProvisionErrorCode,
    pub message: String,
}

impl ProvisionError {
    pub fn new(code: ProvisionErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub fn cancelled() -> Self {
        Self::new(ProvisionErrorCode::Cancelled, "cancelled")
    }

    pub fn io(context: &std::path::Path, error: impl fmt::Display) -> Self {
        Self::new(ProvisionErrorCode::InstallIoFailed, format!("{}: {error}", context.display()))
    }
}

impl fmt::Display for ProvisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ProvisionError {}
