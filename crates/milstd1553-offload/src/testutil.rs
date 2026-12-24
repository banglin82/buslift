//! Shared unit-test fixtures.

use milstd1553_core::{
    BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord,
    Subaddress, Timestamp, TimestampedMessage, TransmitReceive,
};
use milstd1553_validate::validate_message;

use crate::record::{FindingView, NormalizedEvent};

fn event(message: Message) -> NormalizedEvent {
    let report = validate_message(&message);
    let timestamped = TimestampedMessage {
        message,
        timestamp: Timestamp::from_nanos(1_700_000_000_000_000_123),
        bus: BusId::B,
    };
    NormalizedEvent::from_message("test", &timestamped, &report)
}

/// A valid transfer with a status, and an invalid mode command without one
/// (so `subaddress`, `word_count` and `status` are `None`) that carries
/// errors and a warning.
pub(crate) fn sample_events() -> Vec<NormalizedEvent> {
    let rt = RemoteTerminalAddress::new(5).unwrap();
    let command = |subaddress, count| {
        let subaddress = Subaddress::new(subaddress).unwrap();
        CommandWord::new(rt, TransmitReceive::Receive, subaddress, count).unwrap()
    };

    let mut status = StatusWord::nominal(rt);
    status.busy = true;
    status.terminal_flag = true;
    let valid = event(
        Message::new(MessageType::BcToRt, command(12, 2))
            .with_status(status)
            .with_data(vec![DataWord::new(0), DataWord::new(0xFFFF)]),
    );

    let mut invalid = event(Message::new(MessageType::ModeWithoutData, command(0, 10)));
    assert!(invalid.subaddress.is_none() && invalid.word_count.is_none());
    assert_ne!(invalid.validation.errors.len(), 0);
    invalid.validation.warnings.push(FindingView {
        rule: "Example".into(),
        paragraph: "4.0".into(),
        summary: "a warning with a negative detail".into(),
        detail: Some(-7),
    });

    vec![valid, invalid]
}
