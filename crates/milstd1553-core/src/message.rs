//! Message types and the reconstructed message model. MIL-STD-1553C §4.3.3.6.

use crate::command::CommandWord;
use crate::data::DataWord;
use crate::status::StatusWord;

/// The information- and broadcast-transfer formats defined by the standard
/// (§4.3.3.6, FIGURE 6; §4.3.3.6.7, FIGURE 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum MessageType {
    /// Bus controller to RT transfer (§4.3.3.6.1).
    BcToRt,
    /// RT to bus controller transfer (§4.3.3.6.2).
    RtToBc,
    /// RT to RT transfer (§4.3.3.6.3).
    RtToRt,
    /// Mode command without data word (§4.3.3.6.4).
    ModeWithoutData,
    /// Mode command with data word, transmit (§4.3.3.6.5).
    ModeWithDataTransmit,
    /// Mode command with data word, receive (§4.3.3.6.6).
    ModeWithDataReceive,
    /// Broadcast BC to RT(s) transfer (§4.3.3.6.7.1).
    BroadcastBcToRt,
    /// Broadcast RT to RT(s) transfer (§4.3.3.6.7.2).
    BroadcastRtToRt,
    /// Broadcast mode command without data word (§4.3.3.6.7.3).
    BroadcastModeWithoutData,
    /// Broadcast mode command with data word (§4.3.3.6.7.4).
    BroadcastModeWithData,
}

impl MessageType {
    /// Whether this is one of the broadcast transfer formats (§4.3.3.6.7).
    #[must_use]
    pub const fn is_broadcast(self) -> bool {
        matches!(
            self,
            Self::BroadcastBcToRt
                | Self::BroadcastRtToRt
                | Self::BroadcastModeWithoutData
                | Self::BroadcastModeWithData
        )
    }
}

/// A reconstructed 1553 message (§4.3.3.6).
///
/// Fields are optional because the formats differ: e.g. broadcast transfers
/// suppress the status word (§4.3.3.6.7.1), and RT-to-RT transfers carry two
/// command words and two status words (§4.3.3.6.3).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Message {
    /// The transfer format.
    pub message_type: MessageType,
    /// Primary command word (the receive command for RT-to-RT).
    pub command: CommandWord,
    /// Second command word, present only for RT-to-RT transfers (§4.3.3.6.3).
    pub command2: Option<CommandWord>,
    /// Status word from the responding RT, if transmitted.
    pub status: Option<StatusWord>,
    /// Second status word, present only for RT-to-RT transfers (§4.3.3.6.3).
    pub status2: Option<StatusWord>,
    /// Associated data words, in transmission order.
    pub data: Vec<DataWord>,
}

impl Message {
    /// Construct a minimal message of the given type around a command word.
    #[must_use]
    pub fn new(message_type: MessageType, command: CommandWord) -> Self {
        Self {
            message_type,
            command,
            command2: None,
            status: None,
            status2: None,
            data: Vec::new(),
        }
    }

    /// Builder-style setter for the status word.
    #[must_use]
    pub fn with_status(mut self, status: StatusWord) -> Self {
        self.status = Some(status);
        self
    }

    /// Builder-style setter for the data words.
    #[must_use]
    pub fn with_data(mut self, data: Vec<DataWord>) -> Self {
        self.data = data;
        self
    }
}

/// A [`Message`] tagged with the timestamp of its first word and bus channel.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TimestampedMessage {
    /// The reconstructed message.
    pub message: Message,
    /// Timestamp (ns) of the first word of the message.
    pub timestamp: crate::word::Timestamp,
    /// Bus channel the message was observed on.
    pub bus: crate::word::BusId,
}
