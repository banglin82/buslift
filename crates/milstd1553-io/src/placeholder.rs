//! Placeholder for real vendor-device integration.
//!
//! This type marks where a concrete vendor SDK (e.g. a PCIe/USB 1553 card)
//! would be wired in. It deliberately does nothing so the default build never
//! touches hardware; the `TODO` boundaries show exactly what an integrator
//! must implement, and the adapter advertises itself as passive-only.

use milstd1553_core::TimestampedWord;

use crate::adapter::{AdapterCapabilities, BusAdapter, BusCapture};
use crate::error::AdapterError;

/// A non-functional stand-in for a real hardware adapter.
#[derive(Debug, Default)]
pub struct PlaceholderAdapter {
    name: String,
}

impl PlaceholderAdapter {
    /// Create a named placeholder adapter.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl BusAdapter for PlaceholderAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        // Real devices should report their true bus set and timestamping.
        AdapterCapabilities::passive(self.name.clone())
    }

    fn open(&mut self) -> Result<(), AdapterError> {
        // TODO(vendor): acquire the device handle, configure the channel for
        // monitor mode, and arm the receiver. Must remain passive by default.
        Err(AdapterError::Unsupported(
            "placeholder: no hardware backend",
        ))
    }

    fn close(&mut self) -> Result<(), AdapterError> {
        // TODO(vendor): release the device handle.
        Ok(())
    }
}

impl BusCapture for PlaceholderAdapter {
    fn next_word(&mut self) -> Result<Option<TimestampedWord>, AdapterError> {
        // TODO(vendor): drain the device RX FIFO and convert each entry into a
        // `TimestampedWord` (16 info bits + parity + sync category + bus).
        Err(AdapterError::Unsupported(
            "placeholder: no hardware backend",
        ))
    }
}
