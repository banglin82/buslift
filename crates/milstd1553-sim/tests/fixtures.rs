//! Fixtures feed the bus monitor and reconstruct to valid messages.

use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_core::{BusId, MessageType};
use milstd1553_sim::fixtures;

fn run(words: Vec<milstd1553_core::TimestampedWord>) -> Vec<BmEvent> {
    let mut bm = BusMonitor::new();
    let mut events = Vec::new();
    for w in words {
        events.extend(bm.push(w));
    }
    events
}

fn only_message(events: &[BmEvent]) -> (&MessageType, bool) {
    events
        .iter()
        .find_map(|e| match e {
            BmEvent::MessageObserved {
                message,
                validation,
            } => Some((&message.message.message_type, validation.is_valid())),
            _ => None,
        })
        .expect("a message was reconstructed")
}

#[test]
fn bc_to_rt_fixture_reconstructs_and_validates() {
    let events = run(fixtures::bc_to_rt(
        3,
        12,
        &[0x1111, 0x2222, 0x3333],
        BusId::A,
    ));
    let (mt, valid) = only_message(&events);
    assert_eq!(*mt, MessageType::BcToRt);
    assert!(valid);
}

#[test]
fn rt_to_bc_fixture_reconstructs_and_validates() {
    let events = run(fixtures::rt_to_bc(9, 4, &[0xAAAA, 0xBBBB], BusId::B));
    let (mt, valid) = only_message(&events);
    assert_eq!(*mt, MessageType::RtToBc);
    assert!(valid);
}

#[test]
fn mode_without_data_fixture_reconstructs() {
    // Mode code 0b00010 = Transmit Status Word.
    let events = run(fixtures::mode_without_data(5, 0b0_0010, BusId::A));
    let (mt, _valid) = only_message(&events);
    assert_eq!(*mt, MessageType::ModeWithoutData);
}

#[test]
fn corrupt_parity_fixture_flags_validation_error() {
    let mut words = fixtures::bc_to_rt(3, 1, &[0x00FF], BusId::A);
    words[0] = fixtures::with_corrupt_parity(words[0]);
    let events = run(words);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, BmEvent::ValidationError { .. }))
    );
}
