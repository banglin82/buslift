//! Status word. MIL-STD-1553C §4.3.3.5.3.
//!
//! Layout of the 16 information bits (bit-times 4..=19, MSB first):
//! `[RT address:5][message error][instrumentation][service request]`
//! `[reserved:3][broadcast received][busy][subsystem flag]`
//! `[dynamic bus control acceptance][terminal flag]`.

use crate::fields::RemoteTerminalAddress;

/// A decoded status word (§4.3.3.5.3).
///
/// The status word is defined as a collection of independent single-bit
/// flags, so the many `bool` fields mirror the standard directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[allow(clippy::struct_excessive_bools)]
pub struct StatusWord {
    /// Address of the RT transmitting the status word (§4.3.3.5.3.2).
    pub rt_address: RemoteTerminalAddress,
    /// Message error bit, bit-time 9 (§4.3.3.5.3.3).
    pub message_error: bool,
    /// Instrumentation bit, bit-time 10; always logic zero (§4.3.3.5.3.4).
    pub instrumentation: bool,
    /// Service request bit, bit-time 11 (§4.3.3.5.3.5).
    pub service_request: bool,
    /// Reserved bits, bit-times 12..=14; must be logic zero (§4.3.3.5.3.6).
    pub reserved: u8,
    /// Broadcast command received bit, bit-time 15 (§4.3.3.5.3.7).
    pub broadcast_command_received: bool,
    /// Busy bit, bit-time 16 (§4.3.3.5.3.8).
    pub busy: bool,
    /// Subsystem flag bit, bit-time 17 (§4.3.3.5.3.9).
    pub subsystem_flag: bool,
    /// Dynamic bus control acceptance bit, bit-time 18 (§4.3.3.5.3.10).
    pub dynamic_bus_control_acceptance: bool,
    /// Terminal flag bit, bit-time 19 (§4.3.3.5.3.11).
    pub terminal_flag: bool,
}

impl StatusWord {
    /// Construct a "nominal" status word for `rt_address` with all optional
    /// and error flags clear, as a base for tests and encoders.
    #[must_use]
    pub const fn nominal(rt_address: RemoteTerminalAddress) -> Self {
        Self {
            rt_address,
            message_error: false,
            instrumentation: false,
            service_request: false,
            reserved: 0,
            broadcast_command_received: false,
            busy: false,
            subsystem_flag: false,
            dynamic_bus_control_acceptance: false,
            terminal_flag: false,
        }
    }

    /// `true` when the reserved bits (12..=14) are clear as required
    /// (§4.3.3.5.3.6).
    #[must_use]
    pub const fn reserved_bits_clear(self) -> bool {
        self.reserved == 0
    }
}
