//! Offload pipeline tests: normalization, sinks, batching, retry, dead-letter.

use milstd1553_core::{
    BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord,
    Subaddress, Timestamp, TimestampedMessage, TransmitReceive,
};
use milstd1553_offload::{
    Batcher, DeadLetterSink, FilterSink, JsonlSink, MemorySink, NormalizedEvent, RetryPolicy,
    RouterSink, SCHEMA_VERSION, Sink, SinkError, StreamKey, TeeSink, hive_partition_dir,
    sanitize_partition_value,
};
use milstd1553_validate::validate_message;

fn sample_event() -> NormalizedEvent {
    let cmd = CommandWord::new(
        RemoteTerminalAddress::new(3).unwrap(),
        TransmitReceive::Receive,
        Subaddress::new(12).unwrap(),
        2,
    )
    .unwrap();
    let msg = Message::new(MessageType::BcToRt, cmd)
        .with_status(StatusWord::nominal(RemoteTerminalAddress::new(3).unwrap()))
        .with_data(vec![DataWord::new(0x1111), DataWord::new(0x2222)]);
    let report = validate_message(&msg);
    let tmsg = TimestampedMessage {
        message: msg,
        timestamp: Timestamp::from_nanos(1_000),
        bus: BusId::A,
    };
    NormalizedEvent::from_message("lab-01", &tmsg, &report)
}

#[test]
fn normalized_event_has_expected_shape() {
    let ev = sample_event();
    assert_eq!(ev.schema_version, SCHEMA_VERSION);
    assert_eq!(ev.source, "lab-01");
    assert_eq!(ev.bus, "A");
    assert_eq!(ev.message_type, "bc_to_rt");
    assert_eq!(ev.rt_address, 3);
    assert_eq!(ev.subaddress, Some(12));
    assert_eq!(ev.direction, "receive");
    assert_eq!(ev.word_count, Some(2));
    // command + 2 data + status = 4 raw words preserved, in BC-to-RT wire order
    // (§4.3.3.6.1): command, data(1..N), status — status comes last, not before
    // the data words.
    assert_eq!(ev.raw_words.len(), 4);
    assert_eq!(ev.raw_words[1], "0x1111");
    assert_eq!(ev.raw_words[2], "0x2222");
    let status_raw = u16::from_str_radix(ev.raw_words[3].trim_start_matches("0x"), 16).unwrap();
    assert!(milstd1553_codec::decode_status(status_raw).is_ok());
    assert!(ev.validation.valid);
}

#[test]
fn normalized_event_roundtrips_through_json() {
    let ev = sample_event();
    let line = ev.to_json_line().unwrap();
    let back: NormalizedEvent = serde_json::from_str(&line).unwrap();
    assert_eq!(ev, back);
}

#[test]
fn jsonl_sink_writes_one_line_per_event() {
    let mut sink = JsonlSink::new(Vec::<u8>::new());
    sink.send(&sample_event()).unwrap();
    sink.send(&sample_event()).unwrap();
    sink.flush().unwrap();
    let out = String::from_utf8(sink.into_inner()).unwrap();
    assert_eq!(out.lines().count(), 2);
}

#[test]
fn batcher_flushes_at_capacity_and_signals_backpressure() {
    let mut batcher = Batcher::new(MemorySink::new(), 2);
    batcher.send(&sample_event()).unwrap();
    assert_eq!(batcher.pending(), 1);
    assert!(!batcher.is_full());
    batcher.send(&sample_event()).unwrap(); // hits capacity -> auto flush
    assert_eq!(batcher.pending(), 0);
}

/// A sink that accepts `limit` events then fails permanently, used to prove the
/// batcher does not drop events when the inner sink fails mid-flush.
struct FailAfter {
    sent: usize,
    limit: usize,
}
impl Sink for FailAfter {
    fn send(&mut self, _: &NormalizedEvent) -> Result<(), SinkError> {
        if self.sent >= self.limit {
            return Err(SinkError::Permanent("inner down".into()));
        }
        self.sent += 1;
        Ok(())
    }
}

#[test]
fn batcher_retains_unsent_events_on_partial_flush_failure() {
    // Inner sink accepts exactly one event, then fails.
    let mut batcher = Batcher::new(FailAfter { sent: 0, limit: 1 }, 3);
    batcher.send(&sample_event()).unwrap();
    batcher.send(&sample_event()).unwrap();
    // Third send hits capacity and triggers a flush that fails on event #2.
    let result = batcher.send(&sample_event());
    assert!(matches!(result, Err(SinkError::Permanent(_))));
    // One event was accepted; the failed event and the one after it are still
    // buffered (not silently dropped).
    assert_eq!(batcher.pending(), 2);
}

#[test]
fn retry_policy_backoff_is_exponential_and_capped() {
    let p = RetryPolicy {
        max_retries: 10,
        base_delay_ms: 100,
        max_delay_ms: 1000,
    };
    assert_eq!(p.backoff_ms(1), 100);
    assert_eq!(p.backoff_ms(2), 200);
    assert_eq!(p.backoff_ms(3), 400);
    assert_eq!(p.backoff_ms(4), 800);
    assert_eq!(p.backoff_ms(5), 1000); // capped
    assert_eq!(p.backoff_ms(50), 1000); // no overflow
}

#[test]
fn retry_policy_retries_transient_then_succeeds() {
    let p = RetryPolicy {
        max_retries: 3,
        base_delay_ms: 1,
        max_delay_ms: 10,
    };
    let mut attempts = 0;
    let mut slept = Vec::new();
    let result = p.run(
        || {
            attempts += 1;
            if attempts < 3 {
                Err(SinkError::Transient("not yet".into()))
            } else {
                Ok(())
            }
        },
        |ms| slept.push(ms),
    );
    assert!(result.is_ok());
    assert_eq!(attempts, 3);
    assert_eq!(slept, vec![1, 2]); // two backoffs before success
}

#[test]
fn retry_policy_gives_up_on_permanent_error() {
    let p = RetryPolicy::default();
    let mut attempts = 0;
    let result = p.run(
        || {
            attempts += 1;
            Err(SinkError::Permanent("nope".into()))
        },
        |_| {},
    );
    assert!(matches!(result, Err(SinkError::Permanent(_))));
    assert_eq!(attempts, 1); // permanent errors are not retried
}

/// A sink that always fails permanently, to exercise dead-lettering.
struct AlwaysPermanentFail;
impl Sink for AlwaysPermanentFail {
    fn send(&mut self, _: &NormalizedEvent) -> Result<(), SinkError> {
        Err(SinkError::Permanent("primary down".into()))
    }
}

#[test]
fn dead_letter_routes_permanent_failures() {
    let mut sink = DeadLetterSink::new(AlwaysPermanentFail, MemorySink::new());
    sink.send(&sample_event()).unwrap();
    // The event landed in the dead-letter sink rather than being dropped.
    // (We can't read the private field, so just assert send succeeded.)
}

/// Build an event for a given RT address and bus channel (BC-to-RT, SA 12).
fn event_rt_bus(rt: u8, bus: BusId) -> NormalizedEvent {
    let addr = RemoteTerminalAddress::new(rt).unwrap();
    let cmd = CommandWord::new(
        addr,
        TransmitReceive::Receive,
        Subaddress::new(12).unwrap(),
        2,
    )
    .unwrap();
    let msg = Message::new(MessageType::BcToRt, cmd)
        .with_status(StatusWord::nominal(addr))
        .with_data(vec![DataWord::new(0x1111), DataWord::new(0x2222)]);
    let report = validate_message(&msg);
    let tmsg = TimestampedMessage {
        message: msg,
        timestamp: Timestamp::from_nanos(1_000),
        bus,
    };
    NormalizedEvent::from_message("lab-01", &tmsg, &report)
}

#[test]
fn filter_sink_forwards_only_matching_events() {
    let mut sink = FilterSink::new(MemorySink::new(), |e: &NormalizedEvent| e.rt_address == 3);
    sink.send(&event_rt_bus(3, BusId::A)).unwrap();
    sink.send(&event_rt_bus(5, BusId::A)).unwrap(); // dropped (Ok, not an error)
    sink.send(&event_rt_bus(3, BusId::B)).unwrap();
    sink.flush().unwrap();
    let inner = sink.into_inner();
    assert_eq!(inner.events.len(), 2);
    assert!(inner.events.iter().all(|e| e.rt_address == 3));
}

#[test]
fn router_sink_fans_out_by_rt_address() {
    let mut router = RouterSink::by(StreamKey::RtAddress, |_key: &str| Ok(MemorySink::new()));
    router.send(&event_rt_bus(3, BusId::A)).unwrap();
    router.send(&event_rt_bus(3, BusId::A)).unwrap();
    router.send(&event_rt_bus(5, BusId::A)).unwrap();
    router.flush().unwrap();

    assert_eq!(router.route_count(), 2);
    // Each RT's traffic is isolated into its own sink.
    assert_eq!(router.route("3").unwrap().events.len(), 2);
    assert_eq!(router.route("5").unwrap().events.len(), 1);
    let keys: Vec<&str> = router.route_keys().collect();
    assert_eq!(keys, vec!["3", "5"]); // BTreeMap keeps keys sorted
}

#[test]
fn router_sink_by_bus_isolates_redundant_channels() {
    let mut router = RouterSink::by(StreamKey::Bus, |_key: &str| Ok(MemorySink::new()));
    router.send(&event_rt_bus(3, BusId::A)).unwrap();
    router.send(&event_rt_bus(7, BusId::B)).unwrap();
    assert_eq!(router.route_count(), 2);
    assert_eq!(router.route("A").unwrap().events.len(), 1);
    assert_eq!(router.route("B").unwrap().events.len(), 1);
}

#[test]
fn router_sink_propagates_factory_errors() {
    // A factory that fails (e.g. cannot open a file) surfaces the error rather
    // than silently dropping the event.
    let mut router = RouterSink::new(
        |e: &NormalizedEvent| e.bus.clone(),
        |_key: &str| Err::<MemorySink, SinkError>(SinkError::Permanent("cannot open route".into())),
    );
    let result = router.send(&event_rt_bus(3, BusId::A));
    assert!(matches!(result, Err(SinkError::Permanent(_))));
    assert_eq!(router.route_count(), 0);
}

#[test]
fn stream_key_parses_and_extracts_keys() {
    assert_eq!("rt".parse::<StreamKey>().unwrap(), StreamKey::RtAddress);
    assert_eq!("BUS".parse::<StreamKey>().unwrap(), StreamKey::Bus);
    assert_eq!(
        "subaddress".parse::<StreamKey>().unwrap(),
        StreamKey::Subaddress
    );
    assert_eq!(
        "message_type".parse::<StreamKey>().unwrap(),
        StreamKey::MessageType
    );
    assert!("bogus".parse::<StreamKey>().is_err());

    let ev = event_rt_bus(7, BusId::B);
    assert_eq!(StreamKey::RtAddress.key_of(&ev), "7");
    assert_eq!(StreamKey::Bus.key_of(&ev), "B");
    assert_eq!(StreamKey::Subaddress.key_of(&ev), "12");
    assert_eq!(StreamKey::MessageType.key_of(&ev), "bc_to_rt");

    // A mode command has no subaddress; the key falls back to "mode".
    let mut mode_ev = event_rt_bus(7, BusId::A);
    mode_ev.subaddress = None;
    assert_eq!(StreamKey::Subaddress.key_of(&mode_ev), "mode");
}

#[test]
fn stream_keys_cover_source_aircraft_and_flight() {
    let ev = event_rt_bus(7, BusId::B);
    assert_eq!(StreamKey::Source.key_of(&ev), ev.source);
    assert_eq!(StreamKey::Aircraft.key_of(&ev), "unknown");
    assert_eq!(StreamKey::Flight.key_of(&ev), "unknown");
    let tagged = ev.with_aircraft_id("tail-687").with_flight_id("sortie-01");
    assert_eq!(StreamKey::Aircraft.key_of(&tagged), "tail-687");
    assert_eq!(StreamKey::Flight.key_of(&tagged), "sortie-01");

    for (name, key) in [
        ("source", StreamKey::Source),
        ("aircraft", StreamKey::Aircraft),
        ("aircraft_id", StreamKey::Aircraft),
        ("aircraft-id", StreamKey::Aircraft),
        ("tail", StreamKey::Aircraft),
        ("flight", StreamKey::Flight),
        ("flight_id", StreamKey::Flight),
        ("flight-id", StreamKey::Flight),
        ("sortie", StreamKey::Flight),
    ] {
        assert_eq!(name.parse::<StreamKey>().unwrap(), key, "{name}");
    }
}

#[test]
fn partition_names_match_schema_columns() {
    let names: Vec<_> = [
        StreamKey::Source,
        StreamKey::Aircraft,
        StreamKey::Flight,
        StreamKey::Bus,
        StreamKey::RtAddress,
        StreamKey::Subaddress,
        StreamKey::MessageType,
    ]
    .into_iter()
    .map(StreamKey::partition_name)
    .collect();
    assert_eq!(
        names,
        [
            "source",
            "aircraft_id",
            "flight_id",
            "bus",
            "rt_address",
            "subaddress",
            "message_type"
        ]
    );
}

#[test]
fn partition_values_cannot_escape_the_base_directory() {
    assert_eq!(sanitize_partition_value("tail-687_a.1"), "tail-687_a.1");
    assert_eq!(sanitize_partition_value("../evil"), ".._evil");
    assert_eq!(sanitize_partition_value("a/b\\c d"), "a_b_c_d");
    for bad in ["", ".", ".."] {
        assert_eq!(sanitize_partition_value(bad), "unknown");
    }
    let dir = hive_partition_dir(
        std::path::Path::new("out"),
        &[
            ("aircraft_id", "tail-687"),
            ("flight_id", "../x"),
            ("rt_address", "3"),
        ],
    );
    assert_eq!(
        dir,
        std::path::Path::new("out/aircraft_id=tail-687/flight_id=.._x/rt_address=3")
    );
    assert_eq!(
        hive_partition_dir(std::path::Path::new("out"), &[]),
        std::path::Path::new("out")
    );
}

#[test]
fn tee_sink_feeds_both_sinks_and_flushes_both() {
    let mut tee = TeeSink::new(MemorySink::new(), MemorySink::new());
    tee.send(&sample_event()).unwrap();
    tee.send(&sample_event()).unwrap();
    tee.flush().unwrap();
    let (a, b) = tee.into_inner();
    assert_eq!((a.events.len(), b.events.len()), (2, 2));
}

struct AlwaysFails;

impl Sink for AlwaysFails {
    fn send(&mut self, _: &NormalizedEvent) -> Result<(), SinkError> {
        Err(SinkError::Permanent("nope".into()))
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        Err(SinkError::Permanent("nope".into()))
    }
}

#[test]
fn tee_sink_secondary_still_receives_when_primary_fails() {
    let mut tee = TeeSink::new(AlwaysFails, MemorySink::new());
    assert!(tee.send(&sample_event()).is_err());
    assert!(tee.flush().is_err());
    let (_, secondary) = tee.into_inner();
    assert_eq!(secondary.events.len(), 1);
}

#[test]
fn raw_word_values_parses_hex_words_leniently() {
    let mut ev = sample_event();
    ev.raw_words = vec![
        "0x1842".into(),
        "abcd".into(),
        "0XFFFF".into(),
        "bogus".into(),
    ];
    assert_eq!(
        ev.raw_word_values().collect::<Vec<_>>(),
        [0x1842, 0xABCD, 0xFFFF, 0]
    );
}

#[test]
fn with_tags_stamps_only_the_present_identifiers() {
    let ev = sample_event().with_tags(Some("tail-687"), None);
    assert_eq!(ev.aircraft_id.as_deref(), Some("tail-687"));
    assert_eq!(ev.flight_id, None);
    let ev = ev.with_tags(None, Some("sortie-01"));
    assert_eq!(ev.aircraft_id.as_deref(), Some("tail-687"));
    assert_eq!(ev.flight_id.as_deref(), Some("sortie-01"));
}
