//! [`NatsSink`] against an in-process mock server over loopback TCP.
#![cfg(feature = "nats")]

mod common {
    pub mod mock_nats;
}

use std::time::Duration;

use common::mock_nats::MockNats;
use milstd1553_core::{
    BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord,
    Subaddress, Timestamp, TimestampedMessage, TransmitReceive,
};
use milstd1553_offload::{
    NatsConfig, NatsSink, NormalizedEvent, PayloadEncoding, Sink, SinkError, StreamKey,
};
use milstd1553_validate::validate_message;

fn event(rt: u8, source: &str) -> NormalizedEvent {
    let addr = RemoteTerminalAddress::new(rt).unwrap();
    let subaddress = Subaddress::new(12).unwrap();
    let command = CommandWord::new(addr, TransmitReceive::Receive, subaddress, 1).unwrap();
    let message = Message::new(MessageType::BcToRt, command)
        .with_status(StatusWord::nominal(addr))
        .with_data(vec![DataWord::new(0xBEEF)]);
    let report = validate_message(&message);
    let timestamped = TimestampedMessage {
        message,
        timestamp: Timestamp::from_nanos(1_000),
        bus: BusId::A,
    };
    NormalizedEvent::from_message(source, &timestamped, &report)
}

#[test]
fn subject_follows_split_by() {
    let event = event(5, "test");
    let config = NatsConfig::new("nats://unused", "mil1553.raw");
    assert_eq!(config.subject_for(&event), "mil1553.raw");
    let by_rt = config.clone().with_split_by(StreamKey::RtAddress);
    assert_eq!(by_rt.subject_for(&event), "mil1553.raw.5");

    let mut odd = event.clone();
    odd.bus = "a.b >".into();
    let by_bus = config.with_split_by(StreamKey::Bus);
    assert_eq!(by_bus.subject_for(&odd), "mil1553.raw.a_b__");
    odd.bus.clear();
    assert_eq!(by_bus.subject_for(&odd), "mil1553.raw.unknown");
}

#[tokio::test]
async fn publishes_every_encoding_with_headers() {
    for encoding in [
        PayloadEncoding::Json,
        PayloadEncoding::Cbor,
        PayloadEncoding::Protobuf,
    ] {
        let server = MockNats::start();
        let config = NatsConfig::new(&server.url, "mil1553.raw").with_encoding(encoding);
        let mut sink = NatsSink::connect(config).await.unwrap();
        let events = [event(3, "lab\r\nX-Injected: 1"), event(5, "lab")];
        for e in &events {
            sink.send(e).unwrap();
        }
        sink.flush_async().await.unwrap();

        for e in &events {
            let message = server.next();
            assert_eq!(message.subject, "mil1553.raw");
            assert_eq!(
                message.header("Content-Type"),
                Some(encoding.content_type())
            );
            assert_eq!(message.header("X-Buslift-Schema-Version"), Some("1.0"));
            assert_eq!(message.header("X-Buslift-Bus"), Some("A"));
            assert_eq!(message.header("X-Injected"), None);
            assert_eq!(&encoding.decode(&message.payload).unwrap(), e);
        }
        sink.close().await.unwrap();
    }
}

#[tokio::test]
async fn splits_subjects_by_stream_key() {
    let server = MockNats::start();
    let config = NatsConfig::new(&server.url, "bus")
        .with_encoding(PayloadEncoding::Protobuf)
        .with_split_by(StreamKey::RtAddress);
    let mut sink = NatsSink::connect(config).await.unwrap();
    sink.send(&event(3, "lab")).unwrap();
    sink.send(&event(5, "lab")).unwrap();
    // The trait flush only requests one inside a runtime.
    sink.flush().unwrap();
    sink.close().await.unwrap();

    assert_eq!(server.next().subject, "bus.3");
    assert_eq!(server.next().subject, "bus.5");
}

#[tokio::test]
async fn full_queue_is_a_transient_error() {
    let server = MockNats::start();
    let config = NatsConfig::new(&server.url, "bus").with_queue_capacity(1);
    let mut sink = NatsSink::connect(config).await.unwrap();
    let handle = sink.handle();
    let event = event(3, "lab");

    // Nothing is awaited between the sends, so the publisher cannot drain.
    sink.send(&event).unwrap();
    assert!(matches!(sink.send(&event), Err(SinkError::Transient(_))));

    assert!(handle.wait_for_capacity(Duration::from_secs(5)).await);
    sink.send(&event).unwrap();
    sink.close().await.unwrap();
    server.next();
    server.next();
    assert!(server.is_idle());
}

#[tokio::test]
async fn rejected_publishes_surface_on_the_next_flush() {
    let server = MockNats::start();
    let config = NatsConfig::new(&server.url, "bus");
    let mut sink = NatsSink::connect(config).await.unwrap();
    // Larger than the server's 1 MiB limit.
    sink.send(&event(3, &"x".repeat(2 << 20))).unwrap();
    assert!(matches!(
        sink.flush_async().await,
        Err(SinkError::Permanent(_))
    ));
    sink.flush_async().await.unwrap();
}

#[tokio::test]
async fn unusable_subject_is_rejected() {
    let config = NatsConfig::new("nats://127.0.0.1:1", "has space");
    assert!(matches!(
        NatsSink::connect(config).await,
        Err(SinkError::Permanent(_))
    ));
}
