//! Message-reconstruction tests for the passive bus monitor (§4.3.3.6).

use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_codec::{raw_from_command, raw_from_data, raw_from_status};
use milstd1553_core::{
    BusId, CommandWord, DataWord, MessageType, RemoteTerminalAddress, StatusWord, Subaddress,
    Timestamp, TimestampedWord, TransmitReceive,
};
use milstd1553_validate::Rule;

fn rt(v: u8) -> RemoteTerminalAddress {
    RemoteTerminalAddress::new(v).unwrap()
}
fn sa(v: u8) -> Subaddress {
    Subaddress::new(v).unwrap()
}
fn tw(word: milstd1553_core::RawWord, ns: u64) -> TimestampedWord {
    TimestampedWord::new(word, Timestamp::from_nanos(ns), BusId::A)
}

/// Collect the single `MessageObserved` event from a run.
fn messages(events: &[BmEvent]) -> Vec<&BmEvent> {
    events
        .iter()
        .filter(|e| matches!(e, BmEvent::MessageObserved { .. }))
        .collect()
}

#[test]
fn reconstructs_bc_to_rt_message() {
    // §4.3.3.6.1: receive command (count=2) + 2 data words + status.
    let cmd = CommandWord::new(rt(3), TransmitReceive::Receive, sa(12), 2).unwrap();
    let status = StatusWord::nominal(rt(3));

    let mut bm = BusMonitor::new();
    let mut all = Vec::new();
    // command at t=0, words are 20us apart, status after a 6us response gap.
    all.extend(bm.push(tw(raw_from_command(&cmd), 0)));
    all.extend(bm.push(tw(raw_from_data(DataWord::new(0x1111)), 20_000)));
    all.extend(bm.push(tw(raw_from_data(DataWord::new(0x2222)), 40_000)));
    all.extend(bm.push(tw(raw_from_status(&status), 66_000)));

    let msgs = messages(&all);
    assert_eq!(msgs.len(), 1);
    let BmEvent::MessageObserved {
        message,
        validation,
    } = msgs[0]
    else {
        panic!()
    };
    assert_eq!(message.message.message_type, MessageType::BcToRt);
    assert_eq!(message.message.data.len(), 2);
    assert!(message.message.status.is_some());
    assert!(validation.is_valid(), "errors: {:?}", validation.errors);
    // A WordObserved is emitted for every one of the 4 words.
    let words = all
        .iter()
        .filter(|e| matches!(e, BmEvent::WordObserved { .. }))
        .count();
    assert_eq!(words, 4);
}

#[test]
fn reconstructs_rt_to_bc_message() {
    // §4.3.3.6.2: transmit command + status + N data words.
    let cmd = CommandWord::new(rt(7), TransmitReceive::Transmit, sa(4), 3).unwrap();
    let status = StatusWord::nominal(rt(7));

    let mut bm = BusMonitor::new();
    let mut all = Vec::new();
    all.extend(bm.push(tw(raw_from_command(&cmd), 0)));
    all.extend(bm.push(tw(raw_from_status(&status), 28_000)));
    all.extend(bm.push(tw(raw_from_data(DataWord::new(1)), 48_000)));
    all.extend(bm.push(tw(raw_from_data(DataWord::new(2)), 68_000)));
    all.extend(bm.push(tw(raw_from_data(DataWord::new(3)), 88_000)));

    let msgs = messages(&all);
    assert_eq!(msgs.len(), 1);
    let BmEvent::MessageObserved {
        message,
        validation,
    } = msgs[0]
    else {
        panic!()
    };
    assert_eq!(message.message.message_type, MessageType::RtToBc);
    assert_eq!(message.message.data.len(), 3);
    assert!(validation.is_valid(), "errors: {:?}", validation.errors);
}

#[test]
fn reconstructs_mode_command_without_data() {
    // §4.3.3.6.4: mode command (transmit, subaddr=0) + status.
    let cmd = CommandWord::new(rt(2), TransmitReceive::Transmit, sa(0), 0b0_0010).unwrap();
    let status = StatusWord::nominal(rt(2));

    let mut bm = BusMonitor::new();
    let mut all = Vec::new();
    all.extend(bm.push(tw(raw_from_command(&cmd), 0)));
    all.extend(bm.push(tw(raw_from_status(&status), 26_000)));

    let msgs = messages(&all);
    assert_eq!(msgs.len(), 1);
    let BmEvent::MessageObserved { message, .. } = msgs[0] else {
        panic!()
    };
    assert_eq!(message.message.message_type, MessageType::ModeWithoutData);
    assert_eq!(message.message.data.len(), 0);
}

#[test]
fn broadcast_bc_to_rt_completes_without_status() {
    // §4.3.3.6.7.1: broadcast receive, status suppressed.
    let cmd = CommandWord::new(
        RemoteTerminalAddress::BROADCAST,
        TransmitReceive::Receive,
        sa(5),
        1,
    )
    .unwrap();
    let mut bm = BusMonitor::new();
    let mut all = Vec::new();
    all.extend(bm.push(tw(raw_from_command(&cmd), 0)));
    all.extend(bm.push(tw(raw_from_data(DataWord::new(0xABCD)), 20_000)));

    let msgs = messages(&all);
    assert_eq!(msgs.len(), 1);
    let BmEvent::MessageObserved {
        message,
        validation,
    } = msgs[0]
    else {
        panic!()
    };
    assert_eq!(message.message.message_type, MessageType::BroadcastBcToRt);
    assert!(message.message.status.is_none());
    assert!(validation.is_valid(), "errors: {:?}", validation.errors);
}

#[test]
fn flags_response_timeout() {
    // §4.3.3.9: status arriving past 14us is a no-response time-out.
    let cmd = CommandWord::new(rt(3), TransmitReceive::Transmit, sa(4), 1).unwrap();
    let status = StatusWord::nominal(rt(3));
    let mut bm = BusMonitor::new();
    let mut all = Vec::new();
    all.extend(bm.push(tw(raw_from_command(&cmd), 0)));
    // command ends at 20_000; status sync at 20_000 + 15_000 => 15us later.
    all.extend(bm.push(tw(raw_from_status(&status), 35_000)));
    all.extend(bm.push(tw(raw_from_data(DataWord::new(1)), 60_000)));

    assert!(
        all.iter()
            .any(|e| matches!(e, BmEvent::ResponseTimeout { .. }))
    );
}

#[test]
fn flags_response_time_window_violation() {
    // §4.3.3.8: a status that arrives before the 4.0us minimum (here ~2us) is
    // inside the no-response time-out but outside the valid window, so it is
    // surfaced as a ResponseTimeViolation rather than dropped or treated as a
    // timeout.
    let cmd = CommandWord::new(rt(3), TransmitReceive::Transmit, sa(4), 1).unwrap();
    let status = StatusWord::nominal(rt(3));
    let mut bm = BusMonitor::new();
    let mut all = Vec::new();
    all.extend(bm.push(tw(raw_from_command(&cmd), 0)));
    // command ends at 20_000ns; status sync 2_000ns later => 2us (< 4us min).
    all.extend(bm.push(tw(raw_from_status(&status), 22_000)));
    all.extend(bm.push(tw(raw_from_data(DataWord::new(1)), 60_000)));

    assert!(
        all.iter()
            .any(|e| matches!(e, BmEvent::ResponseTimeViolation { .. })),
        "expected a ResponseTimeViolation, got: {all:?}"
    );
    assert!(
        !all.iter()
            .any(|e| matches!(e, BmEvent::ResponseTimeout { .. })),
        "early response must not be reported as a timeout"
    );
}

#[test]
fn flags_bad_parity_word() {
    // §4.4.1.1d: a word with wrong parity emits a ValidationError but is
    // still observed (traffic is not discarded).
    let cmd = CommandWord::new(rt(3), TransmitReceive::Receive, sa(1), 1).unwrap();
    let mut good = raw_from_command(&cmd);
    good.parity = !good.parity; // corrupt parity
    let mut bm = BusMonitor::new();
    let events = bm.push(tw(good, 0));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, BmEvent::WordObserved { .. }))
    );
    assert!(events.iter().any(|e| matches!(
        e,
        BmEvent::ValidationError {
            context: milstd1553_bm::ErrorContext::Word,
            ..
        }
    )));
}

#[test]
fn extreme_timestamp_does_not_panic() {
    let cmd = CommandWord::new(rt(3), TransmitReceive::Receive, sa(1), 1).unwrap();
    let mut bm = BusMonitor::new();
    bm.push(tw(raw_from_command(&cmd), u64::MAX));
    bm.push(tw(raw_from_data(DataWord::new(1)), u64::MAX));
    bm.push(tw(raw_from_status(&StatusWord::nominal(rt(3))), u64::MAX));
}

#[test]
fn interleaved_buses_reconstruct_independently() {
    let words = |addr: u8| {
        let cmd = CommandWord::new(rt(addr), TransmitReceive::Receive, sa(1), 1).unwrap();
        [
            (raw_from_command(&cmd), 0),
            (raw_from_data(DataWord::new(u16::from(addr))), 20_000),
            (raw_from_status(&StatusWord::nominal(rt(addr))), 46_000),
        ]
    };
    let mut bm = BusMonitor::new();
    let mut all = Vec::new();
    for ((word_a, ns_a), (word_b, ns_b)) in words(3).into_iter().zip(words(5)) {
        all.extend(bm.push(tw(word_a, ns_a)));
        all.extend(bm.push(TimestampedWord::new(
            word_b,
            Timestamp::from_nanos(ns_b + 1_000),
            BusId::B,
        )));
    }

    assert!(
        all.iter().all(|e| matches!(
            e,
            BmEvent::WordObserved { .. } | BmEvent::MessageObserved { .. }
        )),
        "unexpected events: {all:?}"
    );
    let observed: Vec<_> = all
        .iter()
        .filter_map(|e| match e {
            BmEvent::MessageObserved {
                message,
                validation,
            } => {
                assert!(validation.is_valid(), "errors: {:?}", validation.errors);
                Some((message.bus, message.message.command.rt_address.value()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(observed, [(BusId::A, 3), (BusId::B, 5)]);
}

#[test]
fn orphan_data_word_reports_an_error() {
    let mut bm = BusMonitor::new();
    let events = bm.push(tw(raw_from_data(DataWord::new(0x1234)), 0));
    assert!(events.iter().any(|e| matches!(
        e,
        BmEvent::ValidationError { validation, .. }
            if !validation.is_valid()
                && validation.errors.iter().any(|f| f.rule == Rule::SyncCategory)
    )));
}

#[test]
fn data_word_in_place_of_status_reports_a_sync_error() {
    let cmd = CommandWord::new(rt(3), TransmitReceive::Transmit, sa(1), 1).unwrap();
    let mut bm = BusMonitor::new();
    bm.push(tw(raw_from_command(&cmd), 0));
    let events = bm.push(tw(raw_from_data(DataWord::new(1)), 28_000));
    assert!(events.iter().any(|e| matches!(
        e,
        BmEvent::ValidationError { validation, .. }
            if validation.errors.iter().any(|f| f.rule == Rule::SyncCategory)
    )));
}

#[test]
fn flush_emits_incomplete_messages() {
    let cmd = CommandWord::new(rt(3), TransmitReceive::Receive, sa(1), 2).unwrap();
    let mut bm = BusMonitor::new();
    bm.push(tw(raw_from_command(&cmd), 0));
    bm.push(tw(raw_from_data(DataWord::new(1)), 20_000));

    let events = bm.flush();
    assert!(matches!(
        events.as_slice(),
        [BmEvent::MessageObserved { message, validation }]
            if message.message.data.len() == 1
                && validation.errors.iter().any(|f| f.rule == Rule::MessageFormat)
    ));
    assert_eq!(bm.flush().len(), 0);
}
