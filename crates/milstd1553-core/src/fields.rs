//! Strongly typed command/status word sub-fields.
//!
//! Each constrained field defined by MIL-STD-1553C is wrapped in a newtype
//! that validates its range at construction time (ADR-0002), so an
//! out-of-range value can never be represented.

use crate::error::CoreError;

/// 5-bit Remote Terminal address. MIL-STD-1553C §4.3.3.5.1.2.
///
/// Decimal address 31 (`11111`) is reserved as the broadcast common address
/// and must not be assigned as a unique RT address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RemoteTerminalAddress(u8);

impl RemoteTerminalAddress {
    /// The broadcast common address, decimal 31 (§4.3.3.5.1.2).
    pub const BROADCAST: Self = Self(31);
    /// Maximum 5-bit value.
    pub const MAX: u8 = 31;

    /// Construct from a raw 5-bit value, validating the range (§4.3.3.5.1.2).
    pub fn new(value: u8) -> Result<Self, CoreError> {
        if value > Self::MAX {
            return Err(CoreError::FieldOutOfRange {
                field: "rt_address",
                value: u16::from(value),
                bits: 5,
                max: u16::from(Self::MAX),
            });
        }
        Ok(Self(value))
    }

    /// The raw 5-bit value.
    #[must_use]
    pub const fn value(self) -> u8 {
        self.0
    }

    /// `true` when this is the broadcast common address (§4.3.3.5.1.2).
    #[must_use]
    pub const fn is_broadcast(self) -> bool {
        self.0 == Self::BROADCAST.0
    }
}

/// Transmit/Receive bit. MIL-STD-1553C §4.3.3.5.1.3.
///
/// A logic zero indicates the RT is to receive; a logic one indicates the
/// RT is to transmit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum TransmitReceive {
    /// Logic zero — the RT is to receive (§4.3.3.5.1.3).
    Receive,
    /// Logic one — the RT is to transmit (§4.3.3.5.1.3).
    Transmit,
}

impl TransmitReceive {
    /// Decode from the single T/R bit (§4.3.3.5.1.3).
    #[must_use]
    pub const fn from_bit(bit: bool) -> Self {
        if bit { Self::Transmit } else { Self::Receive }
    }

    /// Encode to the single T/R bit (§4.3.3.5.1.3).
    #[must_use]
    pub const fn as_bit(self) -> bool {
        matches!(self, Self::Transmit)
    }
}

/// 5-bit subaddress / mode field. MIL-STD-1553C §4.3.3.5.1.4.
///
/// Values `00000` and `11111` are reserved to signal mode-code use and must
/// not be used as ordinary subaddresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Subaddress(u8);

impl Subaddress {
    /// Maximum 5-bit value.
    pub const MAX: u8 = 31;

    /// Construct from a raw 5-bit value, validating the range (§4.3.3.5.1.4).
    pub fn new(value: u8) -> Result<Self, CoreError> {
        if value > Self::MAX {
            return Err(CoreError::FieldOutOfRange {
                field: "subaddress",
                value: u16::from(value),
                bits: 5,
                max: u16::from(Self::MAX),
            });
        }
        Ok(Self(value))
    }

    /// The raw 5-bit value.
    #[must_use]
    pub const fn value(self) -> u8 {
        self.0
    }

    /// `true` when the field signals mode-code use, i.e. `00000` or `11111`
    /// (§4.3.3.5.1.4, §4.3.3.5.1.7).
    #[must_use]
    pub const fn is_mode_indicator(self) -> bool {
        self.0 == 0 || self.0 == 31
    }
}

/// Number of data words in a transfer. MIL-STD-1553C §4.3.3.5.1.5.
///
/// The on-wire 5-bit field encodes 1..=31 directly, with all-zeros meaning a
/// decimal count of 32. This newtype stores the *decoded* count (1..=32).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WordCount(u8);

impl WordCount {
    /// Minimum decoded count.
    pub const MIN: u8 = 1;
    /// Maximum decoded count (§4.3.3.5.1.5: max 32 data words).
    pub const MAX: u8 = 32;

    /// Construct from a decoded count in 1..=32 (§4.3.3.5.1.5).
    pub fn new(count: u8) -> Result<Self, CoreError> {
        if !(Self::MIN..=Self::MAX).contains(&count) {
            return Err(CoreError::WordCountOutOfRange(u16::from(count)));
        }
        Ok(Self(count))
    }

    /// Decode from the raw 5-bit field, where `0` encodes 32 (§4.3.3.5.1.5).
    #[must_use]
    pub const fn from_code(code: u8) -> Self {
        // code is masked to 5 bits by callers; 0 => 32, else the value.
        let masked = code & 0x1F;
        if masked == 0 { Self(32) } else { Self(masked) }
    }

    /// Encode to the raw 5-bit field, where 32 encodes as `0` (§4.3.3.5.1.5).
    #[must_use]
    pub const fn to_code(self) -> u8 {
        if self.0 == 32 { 0 } else { self.0 }
    }

    /// The decoded count (1..=32).
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}
