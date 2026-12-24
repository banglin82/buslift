//! Field-level conformance tests for `milstd1553-core`.
//!
//! These encode constrained-field behaviour from MIL-STD-1553C §4.3.3.5.1.

use milstd1553_core::fields::{RemoteTerminalAddress, Subaddress, TransmitReceive, WordCount};
use milstd1553_core::mode::{ModeCode, ModeFunction};

#[test]
fn rt_address_accepts_full_5_bit_range() {
    // §4.3.3.5.1.2: 5-bit address field, 0..=31.
    for v in 0u8..=31 {
        assert_eq!(RemoteTerminalAddress::new(v).unwrap().value(), v);
    }
    assert!(RemoteTerminalAddress::new(32).is_err());
}

#[test]
fn rt_address_31_is_broadcast() {
    // §4.3.3.5.1.2: decimal 31 is the broadcast common address.
    assert!(RemoteTerminalAddress::new(31).unwrap().is_broadcast());
    assert!(!RemoteTerminalAddress::new(30).unwrap().is_broadcast());
    assert_eq!(RemoteTerminalAddress::BROADCAST.value(), 31);
}

#[test]
fn tr_bit_roundtrip() {
    // §4.3.3.5.1.3: 0 = receive, 1 = transmit.
    assert_eq!(TransmitReceive::from_bit(false), TransmitReceive::Receive);
    assert_eq!(TransmitReceive::from_bit(true), TransmitReceive::Transmit);
    assert!(!TransmitReceive::Receive.as_bit());
    assert!(TransmitReceive::Transmit.as_bit());
}

#[test]
fn subaddress_reserved_values_signal_mode() {
    // §4.3.3.5.1.4: 00000 and 11111 are reserved to signal mode use.
    assert!(Subaddress::new(0).unwrap().is_mode_indicator());
    assert!(Subaddress::new(31).unwrap().is_mode_indicator());
    assert!(!Subaddress::new(1).unwrap().is_mode_indicator());
    assert!(!Subaddress::new(30).unwrap().is_mode_indicator());
    assert!(Subaddress::new(32).is_err());
}

#[test]
fn word_count_zero_code_encodes_32() {
    // §4.3.3.5.1.5: all-zeros field encodes 32, all-ones encodes 31.
    assert_eq!(WordCount::from_code(0).get(), 32);
    assert_eq!(WordCount::from_code(31).get(), 31);
    assert_eq!(WordCount::from_code(1).get(), 1);
    // Round-trip through the wire encoding.
    assert_eq!(WordCount::from_code(0).to_code(), 0);
    assert_eq!(WordCount::new(32).unwrap().to_code(), 0);
    assert_eq!(WordCount::new(31).unwrap().to_code(), 31);
    assert!(WordCount::new(0).is_err());
    assert!(WordCount::new(33).is_err());
}

#[test]
fn mode_code_data_word_requirement_split_at_16() {
    // §4.3.3.5.1.7: 00000..=01111 carry no data; 10000..=11111 carry one.
    for c in 0u8..=15 {
        assert!(!ModeCode::new(c).unwrap().requires_data_word(), "code {c}");
    }
    for c in 16u8..=31 {
        assert!(ModeCode::new(c).unwrap().requires_data_word(), "code {c}");
    }
}

#[test]
fn mode_code_function_table() {
    // TABLE I assigned functions (spot checks).
    assert_eq!(
        ModeCode::new(0b0_0000).unwrap().function(),
        ModeFunction::DynamicBusControl
    );
    assert_eq!(
        ModeCode::new(0b0_0001).unwrap().function(),
        ModeFunction::Synchronize
    );
    assert_eq!(
        ModeCode::new(0b1_0000).unwrap().function(),
        ModeFunction::TransmitVectorWord
    );
    // 01001..=01111 reserved.
    assert_eq!(
        ModeCode::new(0b0_1001).unwrap().function(),
        ModeFunction::Reserved
    );
}

#[test]
fn mode_code_broadcast_allowance() {
    // TABLE I: Dynamic Bus Control and Transmit Status Word disallow broadcast.
    assert!(!ModeCode::new(0b0_0000).unwrap().broadcast_allowed());
    assert!(!ModeCode::new(0b0_0010).unwrap().broadcast_allowed());
    // Synchronize and Reset RT allow broadcast.
    assert!(ModeCode::new(0b0_0001).unwrap().broadcast_allowed());
    assert!(ModeCode::new(0b0_1000).unwrap().broadcast_allowed());
}

#[test]
fn mode_code_out_of_range_rejected() {
    assert!(ModeCode::new(32).is_err());
}
