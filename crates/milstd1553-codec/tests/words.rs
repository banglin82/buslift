//! Bitfield decode/encode conformance tests. MIL-STD-1553C §4.3.3.5.

use milstd1553_codec::{
    check_odd_parity, decode_command, decode_data, decode_status, encode_command, encode_status,
    odd_parity_bit, raw_from_command, raw_parity_ok,
};
use milstd1553_core::{ModeFunction, TransmitReceive};

/// Helper: assemble a 16-bit command information field from fields.
fn cmd_bits(rt: u16, tr: u16, sa: u16, cm: u16) -> u16 {
    (rt << 11) | (tr << 10) | (sa << 5) | cm
}

#[test]
fn command_word_bitfield_decode() {
    // §4.3.3.5.1: RT=3, T/R=receive(0), subaddr=12, count=4.
    let bits = cmd_bits(3, 0, 12, 4);
    let cmd = decode_command(bits).unwrap();
    assert_eq!(cmd.rt_address.value(), 3);
    assert_eq!(cmd.tr, TransmitReceive::Receive);
    assert_eq!(cmd.subaddress.value(), 12);
    assert_eq!(cmd.word_count().unwrap().get(), 4);
    assert!(cmd.mode_code().is_none());
    // Round-trip.
    assert_eq!(encode_command(&cmd), bits);
}

#[test]
fn command_word_word_count_extremes() {
    // §4.3.3.5.1.5: count field 0 => 32 data words; 31 => 31.
    let c32 = decode_command(cmd_bits(1, 1, 5, 0)).unwrap();
    assert_eq!(c32.word_count().unwrap().get(), 32);
    let c31 = decode_command(cmd_bits(1, 1, 5, 31)).unwrap();
    assert_eq!(c31.word_count().unwrap().get(), 31);
}

#[test]
fn mode_code_detection_via_subaddress() {
    // §4.3.3.5.1.4 / §4.3.3.5.1.7: subaddress 00000 or 11111 => mode command.
    let m0 = decode_command(cmd_bits(7, 1, 0, 0b0_0001)).unwrap();
    assert!(m0.is_mode_command());
    assert_eq!(
        m0.mode_code().unwrap().function(),
        ModeFunction::Synchronize
    );
    assert!(m0.word_count().is_none());

    let m31 = decode_command(cmd_bits(7, 1, 31, 0b1_0000)).unwrap();
    assert!(m31.is_mode_command());
    assert_eq!(
        m31.mode_code().unwrap().function(),
        ModeFunction::TransmitVectorWord
    );
    assert!(m31.mode_code().unwrap().requires_data_word());

    // Ordinary subaddress is not a mode command.
    let data = decode_command(cmd_bits(7, 1, 1, 2)).unwrap();
    assert!(!data.is_mode_command());
}

#[test]
fn broadcast_address_detection() {
    // §4.3.3.5.1.2: RT address 11111 (31) is the broadcast common address.
    let bc = decode_command(cmd_bits(31, 0, 1, 2)).unwrap();
    assert!(bc.is_broadcast());
    let unicast = decode_command(cmd_bits(5, 0, 1, 2)).unwrap();
    assert!(!unicast.is_broadcast());
}

#[test]
fn status_word_bitfield_decode() {
    // §4.3.3.5.3: build a status word with several flags set and verify
    // each maps to the correct bit-time.
    // RT=17, message error(bit9)=1, broadcast received(bit15)=1, busy(bit16)=1.
    let value = (17u16 << 11) | (1 << 10) | (1 << 4) | (1 << 3);
    let s = decode_status(value).unwrap();
    assert_eq!(s.rt_address.value(), 17);
    assert!(s.message_error);
    assert!(s.broadcast_command_received);
    assert!(s.busy);
    assert!(!s.service_request);
    assert!(!s.terminal_flag);
    assert!(s.reserved_bits_clear());
    // Round-trip.
    assert_eq!(encode_status(&s), value);
}

#[test]
fn status_word_terminal_and_subsystem_flags() {
    // §4.3.3.5.3.9 / §4.3.3.5.3.11: subsystem flag (bit17) and terminal flag (bit19).
    let value = (2u16 << 11) | (1 << 2) | 1;
    let s = decode_status(value).unwrap();
    assert!(s.subsystem_flag);
    assert!(s.terminal_flag);
    assert!(!s.busy);
}

#[test]
fn data_word_is_transparent() {
    // §4.3.3.5.2.2: 16 bits of application data, no imposed structure.
    for v in [0x0000u16, 0xFFFF, 0xA5A5, 0x1234] {
        assert_eq!(decode_data(v).value(), v);
    }
}

#[test]
fn odd_parity_generation_and_check() {
    // §4.3.3.5.1.6: odd parity over the 16 information bits.
    // 0x0000 has zero ones (even) => parity bit must be 1 to make total odd.
    assert!(odd_parity_bit(0x0000));
    assert!(check_odd_parity(0x0000, true));
    assert!(!check_odd_parity(0x0000, false));

    // 0x0001 has one one (odd) => parity bit must be 0.
    assert!(!odd_parity_bit(0x0001));
    assert!(check_odd_parity(0x0001, false));

    // 0xFFFF has 16 ones (even) => parity bit 1.
    assert!(odd_parity_bit(0xFFFF));
    assert!(check_odd_parity(0xFFFF, true));
}

#[test]
fn generated_raw_word_has_valid_parity() {
    // Every word produced by the codec satisfies odd parity (§4.3.3.5.1.6).
    let cmd = decode_command(cmd_bits(9, 1, 4, 8)).unwrap();
    let raw = raw_from_command(&cmd);
    assert!(raw_parity_ok(&raw));
}
