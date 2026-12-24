//! Mode codes. MIL-STD-1553C §4.3.3.5.1.7 and TABLE I.
//!
//! When the subaddress/mode field is `00000` or `11111`, the word
//! count/mode-code field is decoded as a 5-bit mode command. Codes
//! `00000`–`01111` carry no data word (T/R = 1); codes `10000`–`11111`
//! transfer a single data word.

use crate::error::CoreError;
use crate::fields::TransmitReceive;

/// A 5-bit mode code carried in the word-count/mode-code field
/// (§4.3.3.5.1.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ModeCode(u8);

impl ModeCode {
    /// Maximum 5-bit value.
    pub const MAX: u8 = 31;

    /// Construct from a raw 5-bit code, validating the range (§4.3.3.5.1.7).
    pub fn new(code: u8) -> Result<Self, CoreError> {
        if code > Self::MAX {
            return Err(CoreError::ModeCodeOutOfRange(u16::from(code)));
        }
        Ok(Self(code))
    }

    /// The raw 5-bit code.
    #[must_use]
    pub const fn value(self) -> u8 {
        self.0
    }

    /// `true` for codes `10000`–`11111`, which transfer a single data word
    /// (§4.3.3.5.1.7). Codes `00000`–`01111` carry no data word.
    #[must_use]
    pub const fn requires_data_word(self) -> bool {
        self.0 >= 0b1_0000
    }

    /// The T/R bit value the standard mandates for this mode code
    /// (TABLE I). Returns `None` for codes whose T/R bit is "1 or 0".
    #[must_use]
    pub const fn expected_tr(self) -> Option<TransmitReceive> {
        match self.0 {
            // No-data mode codes (00000..=01111) require T/R = 1 (§4.3.3.5.1.7),
            // as do the fixed-transmit data mode codes per TABLE I.
            0..=0b0_1111 | 0b1_0000 | 0b1_0010 | 0b1_0011 => Some(TransmitReceive::Transmit),
            // Fixed-receive data mode codes per TABLE I.
            0b1_0001 | 0b1_0100 | 0b1_0101 => Some(TransmitReceive::Receive),
            // 10110..=11111 reserved / "1 or 0".
            _ => None,
        }
    }

    /// Whether the broadcast command option may be applied to this mode code
    /// (TABLE I, "Broadcast Command Allowed").
    #[must_use]
    pub const fn broadcast_allowed(self) -> bool {
        matches!(
            self.0,
            0b0_0001 // Synchronize (no data)
                | 0b0_0011 // Initiate Self Test
                | 0b0_0100 // Transmitter Shutdown
                | 0b0_0101 // Override Transmitter Shutdown
                | 0b0_0110 // Inhibit Terminal Flag
                | 0b0_0111 // Override Inhibit Terminal Flag
                | 0b0_1000 // Reset Remote Terminal
                | 0b1_0001 // Synchronize (with data)
                | 0b1_0100 // Selected Transmitter Shutdown
                | 0b1_0101 // Override Selected Transmitter Shutdown
        )
    }

    /// The assigned function for this code, where defined by TABLE I.
    #[must_use]
    pub const fn function(self) -> ModeFunction {
        match self.0 {
            0b0_0000 => ModeFunction::DynamicBusControl,
            0b0_0001 => ModeFunction::Synchronize,
            0b0_0010 => ModeFunction::TransmitStatusWord,
            0b0_0011 => ModeFunction::InitiateSelfTest,
            0b0_0100 => ModeFunction::TransmitterShutdown,
            0b0_0101 => ModeFunction::OverrideTransmitterShutdown,
            0b0_0110 => ModeFunction::InhibitTerminalFlag,
            0b0_0111 => ModeFunction::OverrideInhibitTerminalFlag,
            0b0_1000 => ModeFunction::ResetRemoteTerminal,
            0b1_0000 => ModeFunction::TransmitVectorWord,
            0b1_0001 => ModeFunction::SynchronizeWithData,
            0b1_0010 => ModeFunction::TransmitLastCommand,
            0b1_0011 => ModeFunction::TransmitBitWord,
            0b1_0100 => ModeFunction::SelectedTransmitterShutdown,
            0b1_0101 => ModeFunction::OverrideSelectedTransmitterShutdown,
            // 01001..=01111 and 10110..=11111 are reserved (§4.3.3.5.1.7.10/.17).
            _ => ModeFunction::Reserved,
        }
    }
}

/// Assigned mode-code functions. MIL-STD-1553C TABLE I.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum ModeFunction {
    /// `00000` Dynamic Bus Control (§4.3.3.5.1.7.1).
    DynamicBusControl,
    /// `00001` Synchronize, no data word (§4.3.3.5.1.7.2).
    Synchronize,
    /// `00010` Transmit Status Word (§4.3.3.5.1.7.3).
    TransmitStatusWord,
    /// `00011` Initiate Self Test (§4.3.3.5.1.7.4).
    InitiateSelfTest,
    /// `00100` Transmitter Shutdown (§4.3.3.5.1.7.5).
    TransmitterShutdown,
    /// `00101` Override Transmitter Shutdown (§4.3.3.5.1.7.6).
    OverrideTransmitterShutdown,
    /// `00110` Inhibit Terminal Flag bit (§4.3.3.5.1.7.7).
    InhibitTerminalFlag,
    /// `00111` Override Inhibit Terminal Flag bit (§4.3.3.5.1.7.8).
    OverrideInhibitTerminalFlag,
    /// `01000` Reset Remote Terminal (§4.3.3.5.1.7.9).
    ResetRemoteTerminal,
    /// `10000` Transmit Vector Word (§4.3.3.5.1.7.11).
    TransmitVectorWord,
    /// `10001` Synchronize, with data word (§4.3.3.5.1.7.12).
    SynchronizeWithData,
    /// `10010` Transmit Last Command Word (§4.3.3.5.1.7.13).
    TransmitLastCommand,
    /// `10011` Transmit BIT Word (§4.3.3.5.1.7.14).
    TransmitBitWord,
    /// `10100` Selected Transmitter Shutdown (§4.3.3.5.1.7.15).
    SelectedTransmitterShutdown,
    /// `10101` Override Selected Transmitter Shutdown (§4.3.3.5.1.7.16).
    OverrideSelectedTransmitterShutdown,
    /// Reserved code (§4.3.3.5.1.7.10 / §4.3.3.5.1.7.17).
    Reserved,
}
