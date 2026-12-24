//! Property-based generators (feature `proptest`).
//!
//! These strategies produce arbitrary-but-valid domain values so decoders and
//! validators can be fuzzed for robustness and round-trip properties.

use milstd1553_codec::{encode_command, raw_from_command};
use milstd1553_core::{
    CommandWord, RawWord, RemoteTerminalAddress, Subaddress, SyncType, TransmitReceive,
};
use proptest::prelude::*;

/// Strategy for any valid [`RemoteTerminalAddress`] (0..=31, §4.3.3.5.1.2).
pub fn arb_rt_address() -> impl Strategy<Value = RemoteTerminalAddress> {
    (0u8..=31).prop_map(|v| RemoteTerminalAddress::new(v).expect("0..=31 in range"))
}

/// Strategy for any valid [`Subaddress`] (0..=31, §4.3.3.5.1.4).
pub fn arb_subaddress() -> impl Strategy<Value = Subaddress> {
    (0u8..=31).prop_map(|v| Subaddress::new(v).expect("0..=31 in range"))
}

/// Strategy for the T/R bit (§4.3.3.5.1.3).
pub fn arb_tr() -> impl Strategy<Value = TransmitReceive> {
    prop_oneof![
        Just(TransmitReceive::Receive),
        Just(TransmitReceive::Transmit)
    ]
}

/// Strategy for any valid [`CommandWord`] (§4.3.3.5.1).
pub fn arb_command_word() -> impl Strategy<Value = CommandWord> {
    (arb_rt_address(), arb_tr(), arb_subaddress(), 0u8..=31)
        .prop_map(|(rt, tr, sa, cm)| CommandWord::new(rt, tr, sa, cm).expect("fields in range"))
}

/// Strategy for a parity-correct command [`RawWord`] (§4.3.3.5.1.6).
pub fn arb_valid_command_raw() -> impl Strategy<Value = RawWord> {
    arb_command_word().prop_map(|c| raw_from_command(&c))
}

/// Strategy for an arbitrary 16-bit command field plus a (possibly wrong)
/// parity bit, for decoder-robustness fuzzing.
pub fn arb_arbitrary_raw() -> impl Strategy<Value = RawWord> {
    (any::<u16>(), any::<bool>())
        .prop_map(|(value, parity)| RawWord::new(SyncType::CommandStatus, value, parity))
}

/// Encode/round-trip helper exposed for property assertions.
#[must_use]
pub fn command_roundtrips(cmd: &CommandWord) -> bool {
    milstd1553_codec::decode_command(encode_command(cmd)).is_ok_and(|d| &d == cmd)
}
