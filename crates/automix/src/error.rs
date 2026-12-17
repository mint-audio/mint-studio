//! What makes automix refuse: only input that cannot be used. Anything softer is a diagnostic.
use crate::types::Diagnostic;
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The request does not describe a plannable library (for example no beats, a missing model id, an unsupported value).
    Request(String),
    /// `base` breaks the lock-pinning or id rules, or its locked songs cannot be kept.
    Base(String),
    /// No track with ready stems and nothing locked to keep.
    NoUsableTrack,
    /// A locked song whose stems are not ready, or whose track is missing from the request.
    LockedStemsNotReady(String),
    /// `compile` refuses an arrangement that carries error diagnostics, or that cannot be scheduled.
    Unplayable(Vec<Diagnostic>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Request(message) => write!(f, "invalid request: {message}"),
            Error::Base(message) => write!(f, "invalid base arrangement: {message}"),
            Error::NoUsableTrack => write!(f, "no track with ready stems to place"),
            Error::LockedStemsNotReady(song) => write!(f, "locked song {song} has no ready stems in the request"),
            Error::Unplayable(diagnostics) => {
                write!(f, "arrangement is not playable:")?;
                for d in diagnostics {
                    write!(f, " [{:?}] {}", d.code, d.message)?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for Error {}
