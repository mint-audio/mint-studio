//! `LibraryError { code, message }` with the codes of `library-error-code`.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    InvalidArgument,
    InvalidRule,
    InvalidQuery,
    InvalidCursor,
    DuplicateName,
    Cycle,
    NotAFolder,
    GridLocked,
    Busy,
    ReadOnly,
    NotOpen,
    SchemaTooNew,
    Corrupt,
    IoFailed,
    SourceUnavailable,
    NotResolvable,
    XmlInvalid,
    NoSpace,
    TargetInvalid,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryError {
    pub code: ErrorCode,
    pub message: String,
}

impl LibraryError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        LibraryError { code, message: message.into() }
    }
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = serde_json::to_value(self.code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        write!(f, "{code}: {}", self.message)
    }
}

impl std::error::Error for LibraryError {}

pub type Result<T> = std::result::Result<T, LibraryError>;

pub(crate) fn err<T>(code: ErrorCode, message: impl Into<String>) -> Result<T> {
    Err(LibraryError::new(code, message))
}

pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T> {
    err(ErrorCode::InvalidArgument, message)
}

pub(crate) fn not_found<T>(message: impl Into<String>) -> Result<T> {
    err(ErrorCode::NotFound, message)
}

impl From<rusqlite::Error> for LibraryError {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::ffi::ErrorCode as C;
        let code = match e.sqlite_error_code() {
            Some(C::DatabaseBusy) | Some(C::DatabaseLocked) => ErrorCode::Busy,
            Some(C::ReadOnly) => ErrorCode::ReadOnly,
            Some(C::DatabaseCorrupt) | Some(C::NotADatabase) => ErrorCode::Corrupt,
            Some(C::CannotOpen) | Some(C::SystemIoFailure) | Some(C::DiskFull) | Some(C::PermissionDenied) => ErrorCode::IoFailed,
            Some(C::ConstraintViolation) => ErrorCode::InvalidArgument,
            _ => ErrorCode::IoFailed,
        };
        LibraryError::new(code, format!("database: {e}"))
    }
}

impl From<std::io::Error> for LibraryError {
    fn from(e: std::io::Error) -> Self {
        LibraryError::new(ErrorCode::IoFailed, format!("file system: {e}"))
    }
}

impl From<serde_json::Error> for LibraryError {
    fn from(e: serde_json::Error) -> Self {
        LibraryError::new(ErrorCode::InvalidArgument, format!("json: {e}"))
    }
}
