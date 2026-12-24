//! Adapter behaviour tests.

use milstd1553_codec::raw_from_command;
use milstd1553_core::{
    BusId, CommandWord, RemoteTerminalAddress, Subaddress, Timestamp, TimestampedWord,
    TransmitReceive,
};
use milstd1553_io::{AdapterError, BusAdapter, BusCapture, MockAdapter, PlaceholderAdapter};

fn sample_word(ns: u64) -> TimestampedWord {
    let cmd = CommandWord::new(
        RemoteTerminalAddress::new(3).unwrap(),
        TransmitReceive::Receive,
        Subaddress::new(1).unwrap(),
        1,
    )
    .unwrap();
    TimestampedWord::new(raw_from_command(&cmd), Timestamp::from_nanos(ns), BusId::A)
}

#[test]
fn mock_adapter_is_passive_and_yields_words_in_order() {
    let mut a = MockAdapter::new("test", [sample_word(10), sample_word(20)]);
    assert!(a.capabilities().passive_only);
    // Capturing before open is an error.
    assert!(matches!(a.next_word(), Err(AdapterError::NotOpen)));

    a.open().unwrap();
    assert_eq!(a.next_word().unwrap().unwrap().timestamp.as_nanos(), 10);
    assert_eq!(a.next_word().unwrap().unwrap().timestamp.as_nanos(), 20);
    assert!(a.next_word().unwrap().is_none());
}

#[test]
fn placeholder_adapter_does_not_touch_hardware() {
    let mut a = PlaceholderAdapter::new("vendor-x");
    assert!(a.capabilities().passive_only);
    assert!(matches!(a.open(), Err(AdapterError::Unsupported(_))));
}

#[cfg(feature = "replay")]
#[test]
fn file_replay_adapter_roundtrips_jsonl() {
    use milstd1553_io::FileReplayAdapter;

    let w = sample_word(42);
    let line = serde_json::to_string(&w).unwrap();
    let mut a = FileReplayAdapter::from_jsonl("golden", &format!("{line}\n")).unwrap();
    a.open().unwrap();
    let got = a.next_word().unwrap().unwrap();
    assert_eq!(got.timestamp.as_nanos(), 42);
    assert_eq!(got.bus, BusId::A);
    assert!(matches!(a.next_word(), Err(AdapterError::Exhausted)));
}
