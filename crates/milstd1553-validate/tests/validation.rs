//! Validation conformance tests. MIL-STD-1553C §4.3.3.5, §4.3.3.6, §4.4.

use milstd1553_codec::{raw_from_command, raw_from_data};
use milstd1553_core::{
    CommandWord, DataWord, Message, MessageType, RawWord, RemoteTerminalAddress, StatusWord,
    Subaddress, SyncType, TransmitReceive,
};
use milstd1553_validate::{
    Rule, Severity, validate_command_word, validate_intermessage_gap, validate_message,
    validate_raw_word, validate_response_time, validate_status_word,
};

fn rt(v: u8) -> RemoteTerminalAddress {
    RemoteTerminalAddress::new(v).unwrap()
}
fn sa(v: u8) -> Subaddress {
    Subaddress::new(v).unwrap()
}

#[test]
fn parity_validation_flags_bad_parity() {
    // §4.4.1.1d: a word whose parity is not odd is invalid.
    let cmd = CommandWord::new(rt(3), TransmitReceive::Receive, sa(12), 4).unwrap();
    let good = raw_from_command(&cmd);
    assert!(validate_raw_word(&good).is_valid());

    // Flip the parity bit -> invalid.
    let bad = RawWord::new(good.sync, good.value, !good.parity);
    let report = validate_raw_word(&bad);
    assert!(!report.is_valid());
    assert_eq!(report.errors[0].rule, Rule::OddParity);
    assert_eq!(report.errors[0].rule.paragraph(), "4.4.1.1d / 4.3.3.5.1.6");
}

#[test]
fn data_sync_word_rejected_as_command() {
    // §4.4.1.1a: command words must carry the command/status sync.
    let raw = raw_from_data(DataWord::new(0x1234));
    assert_eq!(raw.sync, SyncType::Data);
    let report = milstd1553_validate::validate_command_status_sync(&raw);
    assert!(!report.is_valid());
    assert_eq!(report.errors[0].rule, Rule::SyncCategory);
}

#[test]
fn status_instrumentation_and_reserved_bits_must_be_zero() {
    // §4.3.3.5.3.4 and §4.3.3.5.3.6.
    let mut s = StatusWord::nominal(rt(5));
    assert!(validate_status_word(&s).is_valid());
    s.instrumentation = true;
    s.reserved = 0b010;
    let report = validate_status_word(&s);
    assert!(!report.is_valid());
    let rules: Vec<_> = report.errors.iter().map(|f| f.rule).collect();
    assert!(rules.contains(&Rule::InstrumentationBitZero));
    assert!(rules.contains(&Rule::ReservedStatusBitsZero));
}

#[test]
fn reserved_mode_code_flagged() {
    // §4.3.3.5.1.7.10: codes 01001..=01111 are reserved.
    let cmd = CommandWord::new(rt(2), TransmitReceive::Transmit, sa(0), 0b0_1010).unwrap();
    let report = validate_command_word(&cmd);
    assert!(!report.is_valid());
    assert!(
        report
            .errors
            .iter()
            .any(|f| f.rule == Rule::ReservedModeCode)
    );
}

#[test]
fn mode_code_wrong_direction_flagged() {
    // TABLE I: Synchronize-without-data (00001) requires T/R = 1 (transmit).
    let cmd = CommandWord::new(rt(2), TransmitReceive::Receive, sa(0), 0b0_0001).unwrap();
    let report = validate_command_word(&cmd);
    assert!(
        report
            .errors
            .iter()
            .any(|f| f.rule == Rule::ModeCodeDirection)
    );
}

#[test]
fn broadcast_transmit_is_illegal() {
    // §4.3.3.6.7: a broadcast cannot ask an RT to transmit.
    let cmd = CommandWord::new(
        RemoteTerminalAddress::BROADCAST,
        TransmitReceive::Transmit,
        sa(1),
        2,
    )
    .unwrap();
    let report = validate_command_word(&cmd);
    assert!(
        report
            .errors
            .iter()
            .any(|f| f.rule == Rule::IllegalBroadcastTransmit)
    );
}

#[test]
fn bc_to_rt_message_validation_passes_for_well_formed() {
    // §4.3.3.6.1: BC-to-RT = receive command + status + N data words.
    let cmd = CommandWord::new(rt(3), TransmitReceive::Receive, sa(12), 4).unwrap();
    let msg = Message::new(MessageType::BcToRt, cmd)
        .with_status(StatusWord::nominal(rt(3)))
        .with_data(vec![
            DataWord::new(1),
            DataWord::new(2),
            DataWord::new(3),
            DataWord::new(4),
        ]);
    let report = validate_message(&msg);
    assert!(report.is_valid(), "errors: {:?}", report.errors);
}

#[test]
fn bc_to_rt_message_validation_detects_count_mismatch() {
    // §4.4.3.6: data word count must match the command word.
    let cmd = CommandWord::new(rt(3), TransmitReceive::Receive, sa(12), 4).unwrap();
    let msg = Message::new(MessageType::BcToRt, cmd)
        .with_status(StatusWord::nominal(rt(3)))
        .with_data(vec![DataWord::new(1), DataWord::new(2)]); // only 2, expected 4
    let report = validate_message(&msg);
    assert!(!report.is_valid());
    assert!(
        report
            .errors
            .iter()
            .any(|f| f.rule == Rule::WordCountMismatch)
    );
}

#[test]
fn bc_to_rt_with_transmit_command_is_wrong_format() {
    // §4.3.3.6.1: BC-to-RT requires a receive command.
    let cmd = CommandWord::new(rt(3), TransmitReceive::Transmit, sa(12), 1).unwrap();
    let msg = Message::new(MessageType::BcToRt, cmd)
        .with_status(StatusWord::nominal(rt(3)))
        .with_data(vec![DataWord::new(1)]);
    let report = validate_message(&msg);
    assert!(report.errors.iter().any(|f| f.rule == Rule::MessageFormat));
}

#[test]
fn mode_without_data_rejects_data_words() {
    // §4.3.3.6.4: a no-data mode command carries no data words.
    let cmd = CommandWord::new(rt(4), TransmitReceive::Transmit, sa(0), 0b0_0001).unwrap();
    let msg = Message::new(MessageType::ModeWithoutData, cmd).with_data(vec![DataWord::new(7)]);
    let report = validate_message(&msg);
    assert!(
        report
            .errors
            .iter()
            .any(|f| f.rule == Rule::WordCountMismatch)
    );
}

#[test]
fn broadcast_message_must_suppress_status() {
    // §4.3.3.6.7.1: broadcast transfers suppress the status word.
    let cmd = CommandWord::new(
        RemoteTerminalAddress::BROADCAST,
        TransmitReceive::Receive,
        sa(5),
        1,
    )
    .unwrap();
    let msg = Message::new(MessageType::BroadcastBcToRt, cmd)
        .with_status(StatusWord::nominal(rt(5)))
        .with_data(vec![DataWord::new(1)]);
    let report = validate_message(&msg);
    assert!(
        report
            .errors
            .iter()
            .any(|f| f.rule == Rule::BroadcastStatusSuppressed)
    );
}

#[test]
fn broadcast_bc_to_rt_data_count_must_match_command() {
    // §4.3.3.6: a broadcast BC-to-RT carries exactly the command's declared
    // data word count. A mismatch (command says 2, only 1 data word present)
    // must be flagged even though the status word is correctly suppressed.
    let cmd = CommandWord::new(
        RemoteTerminalAddress::BROADCAST,
        TransmitReceive::Receive,
        sa(5),
        2,
    )
    .unwrap();
    let msg = Message::new(MessageType::BroadcastBcToRt, cmd).with_data(vec![DataWord::new(1)]);
    let report = validate_message(&msg);
    assert!(
        report
            .errors
            .iter()
            .any(|f| f.rule == Rule::WordCountMismatch),
        "expected WordCountMismatch, got: {:?}",
        report.errors
    );
}

#[test]
fn response_time_window_enforced() {
    // §4.3.3.8: valid 4.0..=12.0 us; §4.3.3.9: >=14.0 us is a timeout.
    assert!(validate_response_time(8_000).is_valid()); // 8 us OK
    let early = validate_response_time(2_000); // 2 us too fast
    assert_eq!(early.errors[0].rule, Rule::ResponseTimeWindow);
    let slow = validate_response_time(13_000); // 13 us too slow (but < 14)
    assert_eq!(slow.errors[0].rule, Rule::ResponseTimeWindow);
    let timeout = validate_response_time(20_000); // 20 us -> timeout
    assert_eq!(timeout.errors[0].rule, Rule::ResponseTimeout);
}

#[test]
fn intermessage_gap_minimum_enforced() {
    // §4.3.3.7: minimum 4.0 us gap.
    assert!(validate_intermessage_gap(5_000).is_valid());
    let report = validate_intermessage_gap(3_000);
    assert_eq!(report.errors[0].rule, Rule::IntermessageGap);
    assert_eq!(report.errors[0].severity, Severity::Error);
}
