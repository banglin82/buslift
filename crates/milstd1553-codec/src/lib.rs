//! # milstd1553-codec
//!
//! Encoding and decoding of MIL-STD-1553C words, plus odd-parity generation
//! and checking (§4.3.3.5). The codec is deliberately *interpretation-free*
//! at the sync level: command and status words share an identical sync
//! (§4.3.3.5.1.1, §4.3.3.5.3.1), so the decision of whether a given word is a
//! command or a status word is made by the bus monitor from protocol
//! context, not here.
//!
//! See `docs/standard-traceability.md` for the requirements matrix.

#![forbid(unsafe_code)]

pub mod decode;
pub mod error;
pub mod parity;

pub use decode::{
    decode_command, decode_data, decode_status, encode_command, encode_data, encode_status,
};
pub use error::CodecError;
pub use parity::{check_odd_parity, odd_parity_bit};

use milstd1553_core::{CommandWord, DataWord, RawWord, StatusWord, SyncType};

/// Build a [`RawWord`] for a command word with the command/status sync and a
/// correctly generated odd-parity bit (§4.3.3.5.1, §4.3.3.5.1.6).
#[must_use]
pub fn raw_from_command(cmd: &CommandWord) -> RawWord {
    let value = encode_command(cmd);
    RawWord::new(SyncType::CommandStatus, value, odd_parity_bit(value))
}

/// Build a [`RawWord`] for a status word with the command/status sync and a
/// correctly generated odd-parity bit (§4.3.3.5.3, §4.3.3.5.1.6).
#[must_use]
pub fn raw_from_status(status: &StatusWord) -> RawWord {
    let value = encode_status(status);
    RawWord::new(SyncType::CommandStatus, value, odd_parity_bit(value))
}

/// Build a [`RawWord`] for a data word with the data sync and a correctly
/// generated odd-parity bit (§4.3.3.5.2, §4.3.3.5.1.6).
#[must_use]
pub fn raw_from_data(data: DataWord) -> RawWord {
    let value = encode_data(data);
    RawWord::new(SyncType::Data, value, odd_parity_bit(value))
}

/// Decode a command word from a [`RawWord`], rejecting words that carry the
/// data sync rather than the command/status sync (§4.3.3.5.1.1).
pub fn decode_command_word(raw: &RawWord) -> Result<CommandWord, CodecError> {
    if raw.sync != SyncType::CommandStatus {
        return Err(CodecError::UnexpectedSync);
    }
    Ok(decode_command(raw.value)?)
}

/// Decode a status word from a [`RawWord`], rejecting words that carry the
/// data sync rather than the command/status sync (§4.3.3.5.3.1).
pub fn decode_status_word(raw: &RawWord) -> Result<StatusWord, CodecError> {
    if raw.sync != SyncType::CommandStatus {
        return Err(CodecError::UnexpectedSync);
    }
    Ok(decode_status(raw.value)?)
}

/// `true` when the raw word's parity bit satisfies odd parity over its
/// information field (§4.3.3.5.1.6).
#[must_use]
pub fn raw_parity_ok(raw: &RawWord) -> bool {
    check_odd_parity(raw.value, raw.parity)
}
