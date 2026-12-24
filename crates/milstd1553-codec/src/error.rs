//! Codec error type.

use milstd1553_core::CoreError;
use thiserror::Error;

/// Errors produced while decoding or encoding words/messages.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum CodecError {
    /// A decoded field violated a core domain constraint.
    #[error("domain constraint violated: {0}")]
    Domain(#[from] CoreError),

    /// The sync category was not the one required to interpret the word.
    ///
    /// e.g. attempting to decode a command/status word from a word that
    /// carries the data sync (§4.3.3.5.1.1 vs §4.3.3.5.2.1).
    #[error("unexpected sync: word carries the data sync, not command/status")]
    UnexpectedSync,
}
