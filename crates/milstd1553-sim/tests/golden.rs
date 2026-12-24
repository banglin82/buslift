//! Standards-derived golden-vector tests.
//!
//! These assert that the codec reproduces every hand-derived encoding in
//! [`milstd1553_sim::golden`] and that the message vectors validate cleanly and
//! serialize in the correct wire order (cross-checked against the offload
//! crate's canonical `raw_words` rendering).

use milstd1553_codec::{
    check_odd_parity, decode_command, decode_data, decode_status, encode_command, encode_data,
    encode_status, odd_parity_bit,
};
use milstd1553_core::{BusId, Timestamp, TimestampedMessage};
use milstd1553_offload::NormalizedEvent;
use milstd1553_sim::golden;
use milstd1553_validate::validate_message;

#[test]
fn command_word_vectors_encode_and_round_trip() {
    for v in golden::command_words() {
        assert_eq!(encode_command(&v.word), v.info, "{} encode", v.name);
        assert_eq!(
            decode_command(v.info).expect("decode"),
            v.word,
            "{} decode",
            v.name
        );
    }
}

#[test]
fn status_word_vectors_encode_and_round_trip() {
    for v in golden::status_words() {
        assert_eq!(encode_status(&v.word), v.info, "{} encode", v.name);
        assert_eq!(
            decode_status(v.info).expect("decode"),
            v.word,
            "{} decode",
            v.name
        );
    }
}

#[test]
fn data_word_vectors_encode_and_round_trip() {
    for v in golden::data_words() {
        assert_eq!(encode_data(v.word), v.info, "{} encode", v.name);
        assert_eq!(decode_data(v.info), v.word, "{} decode", v.name);
    }
}

#[test]
fn parity_vectors_match_odd_parity() {
    for v in golden::parity_cases() {
        assert_eq!(odd_parity_bit(v.info), v.parity, "{} parity bit", v.name);
        assert!(
            check_odd_parity(v.info, v.parity),
            "{} satisfies odd parity",
            v.name
        );
    }
}

/// Every message vector must validate cleanly and serialize in the documented
/// wire order (§4.3.3.6).
fn check_message_vector(v: &golden::MessageVector) {
    let report = validate_message(&v.message);
    assert!(
        report.is_valid(),
        "{} should validate, errors: {:?}",
        v.name,
        report.errors
    );

    let tmsg = TimestampedMessage {
        message: v.message.clone(),
        timestamp: Timestamp::from_nanos(0),
        bus: BusId::A,
    };
    let event = NormalizedEvent::from_message("golden", &tmsg, &report);
    let expected: Vec<String> = v.wire.iter().map(|w| format!("0x{w:04X}")).collect();
    assert_eq!(event.raw_words, expected, "{} wire order", v.name);
}

#[test]
fn message_vectors_validate_and_serialize_in_wire_order() {
    check_message_vector(&golden::bc_to_rt());
    check_message_vector(&golden::rt_to_bc());
    check_message_vector(&golden::rt_to_rt());
    for v in golden::mode_commands() {
        check_message_vector(&v);
    }
    for v in golden::broadcast_commands() {
        check_message_vector(&v);
    }
}
