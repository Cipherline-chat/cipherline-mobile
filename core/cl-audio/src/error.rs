use std::fmt;

/// Everything that can go wrong constructing or reconfiguring an [`Engine`](crate::Engine).
/// Steady-state `push` calls never fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Sample rate outside 8000..=384000 Hz.
    UnsupportedSampleRate(u32),
    /// The resampler could not be built for this rate.
    Resampler(String),
    /// A noise model or the AGC failed to initialise (for `Strong`: the model bytes were rejected).
    Init(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnsupportedSampleRate(r) => write!(f, "unsupported sample rate {r} (need 8000..=384000)"),
            Error::Resampler(e) => write!(f, "resampler: {e}"),
            Error::Init(e) => write!(f, "init: {e}"),
        }
    }
}
impl std::error::Error for Error {}
