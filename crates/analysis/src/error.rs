//! Failures of analysis and cache operations, with the contract's stable codes (`docs/analysis.md`).
use std::fmt;

use mint_studio_stems::types::ErrorCode as StemsCode;
use mint_studio_stems::SplitError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidInput,
    DecodeFailed,
    EmptyAudio,
    StemsNotReady,
    CacheIoFailed,
    QueueClosed,
    Cancelled,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::InvalidInput => "invalid_input",
            ErrorCode::DecodeFailed => "decode_failed",
            ErrorCode::EmptyAudio => "empty_audio",
            ErrorCode::StemsNotReady => "stems_not_ready",
            ErrorCode::CacheIoFailed => "cache_io_failed",
            ErrorCode::QueueClosed => "queue_closed",
            ErrorCode::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisError {
    pub code: ErrorCode,
    pub message: String,
}

impl AnalysisError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub fn cancelled() -> Self {
        Self::new(ErrorCode::Cancelled, "cancelled")
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message)
    }

    pub fn cache_io(context: &std::path::Path, error: impl fmt::Display) -> Self {
        Self::new(ErrorCode::CacheIoFailed, format!("{}: {error}", context.display()))
    }
}

/// The stems crate decodes for analysis; its codes map onto the few analysis can fail with.
impl From<SplitError> for AnalysisError {
    fn from(error: SplitError) -> Self {
        let code = match error.code {
            StemsCode::Cancelled => ErrorCode::Cancelled,
            StemsCode::CacheIoFailed => ErrorCode::CacheIoFailed,
            _ => ErrorCode::DecodeFailed,
        };
        Self::new(code, error.message)
    }
}

impl fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for AnalysisError {}
