//! # milstd1553-core
//!
//! Pure domain types for MIL-STD-1553C (Digital Time Division Command/Response
//! Multiplex Data Bus, 28 February 2018). This crate models *only* the
//! standard's data forms — words, fields, mode codes, messages, and terminal
//! roles — with no hardware, async, or I/O dependencies (ADR-0001).
//!
//! ## Design rules
//! - Constrained fields use newtypes that validate their range at
//!   construction (ADR-0002), so illegal values are unrepresentable.
//! - No panics in library code; fallible construction returns [`CoreError`].
//! - `serde` support is available behind the `serde` feature (ADR-0003).
//!
//! Every standard-derived behaviour cites the relevant MIL-STD-1553C
//! paragraph in its documentation. See `docs/standard-traceability.md` for
//! the full requirements traceability matrix.

#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod command;
pub mod data;
pub mod error;
pub mod fields;
pub mod message;
pub mod mode;
pub mod status;
pub mod terminal;
pub mod word;

pub use command::CommandWord;
pub use data::DataWord;
pub use error::{CoreError, Result};
pub use fields::{RemoteTerminalAddress, Subaddress, TransmitReceive, WordCount};
pub use message::{Message, MessageType, TimestampedMessage};
pub use mode::{ModeCode, ModeFunction};
pub use status::StatusWord;
pub use terminal::{BusController, BusMonitor, RemoteTerminal};
pub use word::{BusId, RawWord, SyncType, Timestamp, TimestampedWord};

/// Physical and structural constants defined by MIL-STD-1553C.
pub mod constants {
    /// Number of information bits per word (§4.3.3.4).
    pub const INFORMATION_BITS: u8 = 16;
    /// Total bit-times per word: 3 sync + 16 information + 1 parity
    /// (§4.3.3.4).
    pub const TOTAL_BIT_TIMES: u8 = 20;
    /// Transmission bit rate, bits per second (§4.3.3.3).
    pub const BIT_RATE_BPS: u32 = 1_000_000;
    /// Maximum data words per message block (§4.3.3.5.1.5).
    pub const MAX_DATA_WORDS: u8 = 32;

    /// Minimum intermessage gap, microseconds (§4.3.3.7).
    pub const INTERMESSAGE_GAP_MIN_US: f64 = 4.0;
    /// Minimum RT response time, microseconds (§4.3.3.8).
    pub const RESPONSE_TIME_MIN_US: f64 = 4.0;
    /// Maximum RT response time, microseconds (§4.3.3.8).
    pub const RESPONSE_TIME_MAX_US: f64 = 12.0;
    /// Minimum no-response time-out, microseconds (§4.3.3.9).
    pub const NO_RESPONSE_TIMEOUT_US: f64 = 14.0;
}
