//! Adapter traits: the hardware abstraction boundary.

use milstd1553_core::{BusId, Timestamp, TimestampedWord};

use crate::error::AdapterError;

/// Static description of what an adapter can do. Used to enforce
/// passive-only operation at runtime (see `passive_only`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AdapterCapabilities {
    /// Human-readable adapter/source name (used as capture `source`).
    pub name: String,
    /// Bus channels this adapter can observe (§A.2 redundant A/B).
    pub buses: Vec<BusId>,
    /// `true` when the adapter is incapable of transmitting (the safe
    /// default). A monitor-only device sets this to `true`.
    pub passive_only: bool,
    /// `true` when the adapter timestamps words in hardware.
    pub hardware_timestamps: bool,
}

impl AdapterCapabilities {
    /// Capabilities for a passive, monitor-only adapter on bus A.
    #[must_use]
    pub fn passive(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            buses: vec![BusId::A],
            passive_only: true,
            hardware_timestamps: false,
        }
    }
}

/// A source of monotonic capture timestamps (§4.3.3.7–§4.3.3.9 timing).
pub trait TimestampSource {
    /// The current capture timestamp.
    fn now(&self) -> Timestamp;
}

/// Read-only capture of bus traffic — the passive bus-monitor primitive
/// (§4.4.4). Pull-based: each call yields the next observed word, if any.
pub trait BusCapture {
    /// Pull the next timestamped word. Returns `Ok(None)` when no word is
    /// currently available but the source remains open;
    /// [`AdapterError::Exhausted`] when the source ends permanently.
    fn next_word(&mut self) -> Result<Option<TimestampedWord>, AdapterError>;
}

/// Lifecycle and capability surface common to all adapters.
pub trait BusAdapter {
    /// Report the adapter's capabilities.
    fn capabilities(&self) -> AdapterCapabilities;

    /// Open the adapter for capture.
    fn open(&mut self) -> Result<(), AdapterError>;

    /// Close the adapter.
    fn close(&mut self) -> Result<(), AdapterError>;
}

/// Transmit capability — **lab/simulation only**.
///
/// This trait is only available with the `unstable-hardware` feature so the
/// default build cannot transmit onto a bus (see `docs/safety.md`).
/// Implementations must refuse to transmit unless explicitly placed in a
/// controlled lab mode.
#[cfg(feature = "unstable-hardware")]
pub trait TransmitCapable: BusAdapter {
    /// Transmit a raw word onto the bus. Implementations MUST guard this
    /// behind an explicit, operator-acknowledged lab-mode flag.
    fn transmit(&mut self, word: milstd1553_core::RawWord, bus: BusId) -> Result<(), AdapterError>;
}
