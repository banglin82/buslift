//! Terminal role markers. MIL-STD-1553C §4.4.
//!
//! These types model the *roles* a terminal can play on the bus. `buslift`'s
//! default and primary use case is the passive [`BusMonitor`] role
//! (§4.4.4); the [`BusController`] role is provided for completeness and for
//! lab/simulation use only — it must never drive an operational bus.

use crate::fields::RemoteTerminalAddress;

/// Bus controller role (§4.4.2). Only one terminal may actively control a
/// bus at a time. Transmit capability is gated behind explicit lab features
/// elsewhere in the workspace; this type is a passive descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BusController;

/// Remote terminal role (§4.4.3), identified by its unique address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RemoteTerminal {
    /// The RT's unique address (§4.3.3.5.1.2).
    pub address: RemoteTerminalAddress,
}

impl RemoteTerminal {
    /// Create an RT descriptor for `address`.
    #[must_use]
    pub const fn new(address: RemoteTerminalAddress) -> Self {
        Self { address }
    }
}

/// Bus monitor role (§4.4.4). A monitor receives bus traffic and extracts
/// information strictly for off-line use and must not respond to messages
/// except one containing its own unique address, if assigned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BusMonitor {
    /// Optional unique address assigned to the monitor (§4.4.4).
    pub address: Option<RemoteTerminalAddress>,
}
