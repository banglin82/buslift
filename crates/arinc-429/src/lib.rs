//! # arinc-429
//!
//! Foundation for **ARINC 429** ("Mark 33 Digital Information Transfer
//! System", DITS) word decoding. This crate implements the basic transmission
//! element of ARINC 429 — the **32-bit word** — and the field accessors shared
//! by every word kind:
//!
//! - bits 1-8: the [`Label`], transmitted least-significant-bit first so the
//!   conventional 3-octal-digit label is the *bit-reversed* low byte
//!   (§2.6.1.4);
//! - bits 9-10: the source/destination identifier (SDI, §2.4.4);
//! - bits 11-29: the data field (§2.4.3), with bit 29 doubling as the BNR sign
//!   bit (§2.4.5.2);
//! - bits 30-31: the sign/status matrix ([`Ssm`], §2.4.5);
//! - bit 32: odd parity over the whole word (§2.4.6).
//!
//! The central type is [`Arinc429Word`]. It exposes infallible bit accessors
//! over a `u32` plus parity helpers. Higher-level interpreters — BNR
//! (§2.4.5.2), BCD (§2.4.5.1), discrete (§2.4.5.3), and engineering-unit
//! conversion — are layered on top in the [`bnr`], [`bcd`], [`discrete`], and
//! [`engineering`] modules.
//!
//! ## Design contract
//! - Bit numbering follows the standard: bit 1 is the LSB, bit 32 is the MSB.
//!   Internally a word is stored in a `u32` with on-wire bit `n` at `u32` bit
//!   `n - 1`.
//! - No panics in library code: every fallible path returns
//!   [`Arinc429Error`]; pure bit accessors over a `u32` are infallible.
//! - `#![forbid(unsafe_code)]`.
//!
//! Field-level behaviour cites the governing ARINC Specification 429
//! paragraph in its documentation and tests; standard prose is summarized, not
//! reproduced.

#![forbid(unsafe_code)]

pub mod bcd;
pub mod bnr;
pub mod discrete;
pub mod engineering;
pub mod error;
pub mod label;
pub mod ssm;
pub mod word;

pub use error::{Arinc429Error, Result};
pub use label::Label;
pub use ssm::{Ssm, WordKind};
pub use word::Arinc429Word;

/// High-speed bit rate in bits per second (§2.5.1.1).
///
/// ARINC 429 defines a single high-speed rate of 100 kbit/s.
pub const HIGH_SPEED_BPS: u32 = 100_000;

/// Lower bound of the low-speed bit-rate range, in bits per second
/// (§2.5.1.2).
///
/// The low-speed rate is specified as a range; transmitters operate at a
/// nominal value selected from `LOW_SPEED_MIN_BPS..=LOW_SPEED_MAX_BPS`.
pub const LOW_SPEED_MIN_BPS: u32 = 12_000;

/// Upper bound of the low-speed bit-rate range, in bits per second
/// (§2.5.1.2).
pub const LOW_SPEED_MAX_BPS: u32 = 14_500;

/// Minimum inter-word gap, expressed in bit-times (§2.5.4).
///
/// A minimum of four bit-times of NULL (no transmission) separates two
/// consecutive 32-bit words; this gap also delimits word boundaries on the
/// bus.
pub const MIN_WORD_GAP_BIT_TIMES: u32 = 4;
