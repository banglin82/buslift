//! # milstd1553-validate
//!
//! Validators that check MIL-STD-1553C words and messages against the
//! standard's rules. Every validator produces structured [`Finding`]s rather
//! than strings, and every [`Rule`] carries the standard paragraph it
//! enforces (`Rule::paragraph`), so findings are fully traceable.
//!
//! Validity semantics follow the standard's notion of word/message validity
//! (§4.4.1.1, §4.4.3): error-severity findings make a word or message
//! non-conformant; warnings flag deviations without invalidating it.

#![forbid(unsafe_code)]

pub mod finding;
pub mod message;
pub mod timing;
pub mod word;

pub use finding::{Finding, Rule, Severity, ValidationReport};
pub use message::validate_message;
pub use timing::{validate_intermessage_gap, validate_response_time};
pub use word::{
    validate_command_status_sync, validate_command_word, validate_raw_word, validate_status_word,
};
