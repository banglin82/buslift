//! Command word. MIL-STD-1553C §4.3.3.5.1.
//!
//! Layout of the 16 information bits (bit-times 4..=19, MSB first):
//! `[RT address:5][T/R:1][subaddress/mode:5][word count/mode code:5]`.

use crate::error::CoreError;
use crate::fields::{RemoteTerminalAddress, Subaddress, TransmitReceive, WordCount};
use crate::mode::ModeCode;

/// A decoded command word (§4.3.3.5.1).
///
/// The trailing 5-bit field is stored raw because its meaning depends on the
/// subaddress: it is a word count for ordinary subaddresses and a mode code
/// when the subaddress signals mode use (§4.3.3.5.1.4, §4.3.3.5.1.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CommandWord {
    /// RT address field (§4.3.3.5.1.2).
    pub rt_address: RemoteTerminalAddress,
    /// Transmit/Receive bit (§4.3.3.5.1.3).
    pub tr: TransmitReceive,
    /// Subaddress/mode field (§4.3.3.5.1.4).
    pub subaddress: Subaddress,
    /// Raw 5-bit word-count/mode-code field (§4.3.3.5.1.5).
    count_or_mode: u8,
}

impl CommandWord {
    /// Construct a command word from typed fields plus the raw 5-bit
    /// count/mode field.
    pub fn new(
        rt_address: RemoteTerminalAddress,
        tr: TransmitReceive,
        subaddress: Subaddress,
        count_or_mode: u8,
    ) -> Result<Self, CoreError> {
        if count_or_mode > 0x1F {
            return Err(CoreError::FieldOutOfRange {
                field: "count_or_mode",
                value: u16::from(count_or_mode),
                bits: 5,
                max: 0x1F,
            });
        }
        Ok(Self {
            rt_address,
            tr,
            subaddress,
            count_or_mode,
        })
    }

    /// The raw 5-bit count/mode field as transmitted.
    #[must_use]
    pub const fn count_or_mode_field(self) -> u8 {
        self.count_or_mode
    }

    /// `true` when the subaddress signals a mode command (§4.3.3.5.1.4).
    #[must_use]
    pub const fn is_mode_command(self) -> bool {
        self.subaddress.is_mode_indicator()
    }

    /// `true` when addressed to the broadcast common address (§4.3.3.5.1.2).
    #[must_use]
    pub const fn is_broadcast(self) -> bool {
        self.rt_address.is_broadcast()
    }

    /// The decoded data word count, or `None` for a mode command
    /// (§4.3.3.5.1.5).
    #[must_use]
    pub fn word_count(self) -> Option<WordCount> {
        if self.is_mode_command() {
            None
        } else {
            Some(WordCount::from_code(self.count_or_mode))
        }
    }

    /// The decoded mode code, or `None` for a data-transfer command
    /// (§4.3.3.5.1.7).
    #[must_use]
    pub fn mode_code(self) -> Option<ModeCode> {
        if self.is_mode_command() {
            // count_or_mode is already range-checked to 5 bits.
            ModeCode::new(self.count_or_mode).ok()
        } else {
            None
        }
    }
}
