//! Importer tests over the committed `testdata/` samples.
//!
//! Public CSV datasets are treated as **message-level fixtures**: the tests
//! assert the reconstructed message structure (type, addressing, data, label),
//! not low-level encoding. The Chapter 10 importer additionally decodes the
//! on-the-wire words, so its output is compared against the golden vectors.

use milstd1553_core::{MessageType, TransmitReceive};
use milstd1553_sim::golden;
use milstd1553_sim::import::RecordLabel;
use milstd1553_sim::import::{
    bgu::parse_bgu_csv, ch10::parse_ch10_1553_format1, isot::parse_isot_csv,
};
use milstd1553_validate::validate_message;

const ISOT: &str = include_str!("../../../testdata/isot/sample.csv");
const BGU: &str = include_str!("../../../testdata/bgu/sample.csv");
const CH10: &[u8] = include_bytes!("../../../testdata/ch10/sample.c10");

#[test]
fn isot_sample_parses_to_expected_messages() {
    let msgs = parse_isot_csv(ISOT).expect("ISOT parse");
    assert_eq!(msgs.len(), 4);

    // Row 0: BC-to-RT, RT 3 subaddress 12, two data words, benign.
    let m0 = &msgs[0].message.message;
    assert_eq!(m0.message_type, MessageType::BcToRt);
    assert_eq!(m0.command.rt_address.value(), 3);
    assert_eq!(m0.command.subaddress.value(), 12);
    assert_eq!(m0.command.tr, TransmitReceive::Receive);
    assert_eq!(m0.data.len(), 2);
    assert_eq!(m0.data[0].value(), 0x1111);
    assert_eq!(msgs[0].label, RecordLabel::Benign);

    // Row 2: RT-to-RT, malicious, two command words and two status words.
    let m2 = &msgs[2].message.message;
    assert_eq!(m2.message_type, MessageType::RtToRt);
    assert_eq!(m2.command.rt_address.value(), 7);
    assert_eq!(m2.command2.expect("xmit cmd").rt_address.value(), 9);
    assert!(m2.status.is_some() && m2.status2.is_some());
    assert_eq!(msgs[2].label, RecordLabel::Malicious);

    // Row 3: mode command without data.
    let m3 = &msgs[3].message.message;
    assert_eq!(m3.message_type, MessageType::ModeWithoutData);
    assert_eq!(m3.command.mode_code().expect("mode").value(), 2);

    for m in &msgs {
        assert!(
            validate_message(&m.message.message).is_valid(),
            "ISOT message should validate: {:?}",
            m.message.message
        );
    }
}

#[test]
fn bgu_sample_parses_and_preserves_attack_label() {
    let msgs = parse_bgu_csv(BGU).expect("BGU parse");
    assert_eq!(msgs.len(), 3);

    let m0 = &msgs[0].message.message;
    assert_eq!(m0.message_type, MessageType::BcToRt);
    assert_eq!(m0.command.rt_address.value(), 3);
    assert_eq!(m0.data.len(), 2);
    assert_eq!(msgs[0].label, RecordLabel::Benign);

    let m1 = &msgs[1].message.message;
    assert_eq!(m1.message_type, MessageType::RtToBc);
    assert_eq!(m1.command.tr, TransmitReceive::Transmit);

    // Last row is the injected RT-spoofing message.
    assert_eq!(msgs[2].label, RecordLabel::Malicious);
    assert_eq!(msgs[2].message.message.command.rt_address.value(), 7);

    for m in &msgs {
        assert!(validate_message(&m.message.message).is_valid());
    }
}

#[test]
fn ch10_sample_reconstructs_golden_messages() {
    let msgs = parse_ch10_1553_format1(CH10).expect("Ch10 parse");
    assert_eq!(msgs.len(), 4);

    // The packet was generated from the golden wire vectors, so the decoded
    // messages must match them exactly (word-level round-trip).
    assert_eq!(msgs[0].message.message, golden::bc_to_rt().message);
    assert_eq!(msgs[1].message.message, golden::rt_to_bc().message);
    assert_eq!(msgs[2].message.message, golden::rt_to_rt().message);
    assert_eq!(msgs[3].message.message, golden::mode_commands()[0].message);

    // Intra-packet timestamps are preserved.
    assert_eq!(msgs[0].message.timestamp.as_nanos(), 1_000_000);
    assert_eq!(msgs[3].message.timestamp.as_nanos(), 4_000_000);

    for m in &msgs {
        assert!(validate_message(&m.message.message).is_valid());
    }
}

#[test]
fn ch10_rejects_non_1553_packet() {
    // Truncated / wrong sync should be a clean error, never a panic.
    assert!(parse_ch10_1553_format1(&[0u8; 4]).is_err());
    let mut bad = CH10.to_vec();
    bad[0] = 0x00;
    bad[1] = 0x00;
    assert!(parse_ch10_1553_format1(&bad).is_err());
}
