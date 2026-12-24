//! Raw on-wire word representation and capture metadata.
//!
//! A 1553 word is 20 bit-times: a 3-bit-time sync waveform, 16 information
//! bits, and one parity bit (§4.3.3.4). Hardware adapters typically deliver
//! the 16 information bits as a `u16`, the sync category, and the parity bit
//! separately; [`RawWord`] mirrors that shape and stays decoupled from how
//! the bits are interpreted (command vs. status vs. data).

/// Sync waveform category reported by hardware. MIL-STD-1553C §4.3.3.5.1.1,
/// §4.3.3.5.2.1, §4.3.3.5.3.1.
///
/// Command and status words share an identical sync waveform (FIGURE 4), so
/// the sync alone cannot distinguish them — that requires protocol context
/// (handled by the bus monitor). Data words use a distinct sync (FIGURE 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum SyncType {
    /// Command/Status sync waveform (§4.3.3.5.1.1, §4.3.3.5.3.1).
    CommandStatus,
    /// Data-word sync waveform (§4.3.3.5.2.1).
    Data,
}

/// Redundant data bus channel. MIL-STD-1553C §A.2 (dual standby redundancy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum BusId {
    /// Primary bus channel.
    A,
    /// Redundant bus channel.
    B,
    /// Channel not reported by the adapter.
    Unknown,
}

/// Capture timestamp in nanoseconds relative to a capture-session epoch.
///
/// The standard's timing requirements (§4.3.3.7–§4.3.3.9) are specified in
/// microseconds; nanosecond resolution preserves them with headroom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Timestamp(pub u64);

impl Timestamp {
    /// Construct from nanoseconds.
    #[must_use]
    pub const fn from_nanos(nanos: u64) -> Self {
        Self(nanos)
    }

    /// Nanoseconds since the capture epoch.
    #[must_use]
    pub const fn as_nanos(self) -> u64 {
        self.0
    }

    /// Saturating elapsed nanoseconds since an earlier timestamp.
    #[must_use]
    pub const fn since(self, earlier: Timestamp) -> u64 {
        self.0.saturating_sub(earlier.0)
    }
}

/// A raw 1553 word as delivered by an adapter: the 16 information bits, the
/// parity bit, and the sync category (§4.3.3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RawWord {
    /// Sync waveform category reported by hardware.
    pub sync: SyncType,
    /// The 16 information bits (bit-times 4..=19), MSB transmitted first.
    pub value: u16,
    /// The parity bit (bit-time 20) reported by hardware (§4.3.3.5.1.6).
    pub parity: bool,
}

impl RawWord {
    /// Construct a raw word from its parts.
    #[must_use]
    pub const fn new(sync: SyncType, value: u16, parity: bool) -> Self {
        Self {
            sync,
            value,
            parity,
        }
    }

    /// Extract the 5-bit Remote Terminal address field (bit-times 4..=8).
    ///
    /// Applies to both command and status words (§4.3.3.5.1.2, §4.3.3.5.3.2).
    #[must_use]
    pub const fn rt_address_field(self) -> u8 {
        ((self.value >> 11) & 0x1F) as u8
    }
}

/// A [`RawWord`] tagged with the capture timestamp and bus channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TimestampedWord {
    /// The raw word as captured.
    pub word: RawWord,
    /// Capture timestamp (nanoseconds since capture epoch).
    pub timestamp: Timestamp,
    /// Bus channel the word was observed on.
    pub bus: BusId,
}

impl TimestampedWord {
    /// Construct a timestamped word.
    #[must_use]
    pub const fn new(word: RawWord, timestamp: Timestamp, bus: BusId) -> Self {
        Self {
            word,
            timestamp,
            bus,
        }
    }
}
