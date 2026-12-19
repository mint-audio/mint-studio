//! What makes automix refuse: only input that cannot be used. Anything softer is a diagnostic.
use crate::types::Diagnostic;
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The request does not describe a plannable library (for example no beats, a missing model id, an unsupported value).
    Request(String),
    /// `base` breaks the lock-pinning or id rules, or its locked songs cannot be kept.
    Base(String),
    /// No track has a reliable beat grid, and nothing is locked to keep. Its message says what to do, because the caller
    /// usually shows it as is.
    NoUsableTrack,
    /// A locked song that plays stems whose stems are not ready, or whose track is missing from the request.
    LockedStemsNotReady(String),
    /// `request.preview` breaks its rules: the wrong tracks, stems not ready, an unreliable grid, or no room for the change.
    Preview(String),
    /// `CompileOptions` break their rules: an empty or repeated deck list, a deck outside 1–4, `cue_only` with export.
    Options(String),
    /// `compile` refuses an arrangement that carries error diagnostics, or that cannot be scheduled.
    Unplayable(Vec<Diagnostic>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Request(message) => write!(f, "invalid request: {message}"),
            Error::Base(message) => write!(f, "invalid base arrangement: {message}"),
            Error::NoUsableTrack => write!(f, "none of the songs can be placed: a song needs a beat grid that matches its tempo. Analyse the songs again, then plan again"),
            Error::LockedStemsNotReady(song) => write!(f, "locked song {song} has no ready stems in the request"),
            Error::Preview(message) => write!(f, "invalid transition preview: {message}"),
            Error::Options(message) => write!(f, "invalid compile options: {message}"),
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
