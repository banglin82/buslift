//! Throughput of [`NatsSink`] against a live NATS server, per
//! [`PayloadEncoding`].
//!
//! The server is `NATS_URL` (default `nats://127.0.0.1:4222`); without one the
//! benchmarks are skipped. `nats_publish` ends once the events are written to
//! the connection, `nats_pubsub` once a subscriber has received and decoded
//! them all.

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use futures_util::StreamExt;
use milstd1553_core::{
    BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord,
    Subaddress, Timestamp, TimestampedMessage, TransmitReceive,
};
use milstd1553_offload::{NatsConfig, NatsSink, NormalizedEvent, PayloadEncoding, Sink};
use milstd1553_validate::validate_message;
use tokio::runtime::Runtime;

const EVENTS: u64 = 1024;
const ENCODINGS: [PayloadEncoding; 3] = [
    PayloadEncoding::Json,
    PayloadEncoding::Cbor,
    PayloadEncoding::Protobuf,
];

fn event(i: u64) -> NormalizedEvent {
    let addr = RemoteTerminalAddress::new(u8::try_from(i % 30 + 1).unwrap()).unwrap();
    let subaddress = Subaddress::new(12).unwrap();
    let command = CommandWord::new(addr, TransmitReceive::Receive, subaddress, 4).unwrap();
    let message = Message::new(MessageType::BcToRt, command)
        .with_status(StatusWord::nominal(addr))
        .with_data((0..4).map(DataWord::new).collect());
    let report = validate_message(&message);
    let timestamped = TimestampedMessage {
        message,
        timestamp: Timestamp::from_nanos(1_700_000_000_000_000_000 + i * 200_000),
        bus: BusId::A,
    };
    NormalizedEvent::from_message("bench", &timestamped, &report)
}

async fn connect(url: &str, subject: &str, encoding: PayloadEncoding) -> NatsSink {
    let config = NatsConfig::new(url, subject)
        .with_encoding(encoding)
        .with_queue_capacity(2048);
    NatsSink::connect(config).await.unwrap()
}

async fn publish(sink: &mut NatsSink, events: &[NormalizedEvent]) {
    for event in events {
        sink.send(black_box(event)).unwrap();
    }
    sink.flush_async().await.unwrap();
}

fn bench_nats(c: &mut Criterion) {
    let url = std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into());
    let runtime = Runtime::new().unwrap();
    // Dropping a subscriber needs a runtime context.
    let _guard = runtime.enter();
    let client = match runtime.block_on(async_nats::connect(&url)) {
        Ok(client) => client,
        Err(e) => {
            eprintln!(
                "skipping live NATS benchmarks: no server at {url} ({e}). Start one with:\n  \
                 podman run --rm -p 4222:4222 docker.io/library/nats:2.10-alpine"
            );
            return;
        }
    };
    let events: Vec<NormalizedEvent> = (0..EVENTS).map(event).collect();
    let subject =
        |group: &str, encoding| format!("buslift.bench.{}.{group}.{encoding}", std::process::id());

    let mut group = c.benchmark_group("nats_publish");
    group.throughput(Throughput::Elements(EVENTS));
    for encoding in ENCODINGS {
        let subject = subject("publish", encoding);
        let mut sink = runtime.block_on(connect(&url, &subject, encoding));
        group.bench_function(encoding.to_string(), |b| {
            b.iter(|| runtime.block_on(publish(&mut sink, &events)));
        });
        runtime.block_on(sink.close()).unwrap();
    }
    group.finish();

    let mut group = c.benchmark_group("nats_pubsub");
    group.throughput(Throughput::Elements(EVENTS));
    for encoding in ENCODINGS {
        let subject = subject("pubsub", encoding);
        let (mut sink, mut subscriber) = runtime.block_on(async {
            let mut subscriber = client.subscribe(subject.clone()).await.unwrap();
            // Its own echo shows the server has registered the subscription.
            client
                .publish(subject.clone(), "ready".into())
                .await
                .unwrap();
            client.flush().await.unwrap();
            subscriber.next().await.unwrap();
            (connect(&url, &subject, encoding).await, subscriber)
        });
        group.bench_function(encoding.to_string(), |b| {
            b.iter(|| {
                runtime.block_on(async {
                    publish(&mut sink, &events).await;
                    for _ in 0..EVENTS {
                        let message =
                            tokio::time::timeout(Duration::from_secs(5), subscriber.next())
                                .await
                                .expect("every published event arrives")
                                .unwrap();
                        black_box(encoding.decode(&message.payload).unwrap());
                    }
                });
            });
        });
        runtime.block_on(sink.close()).unwrap();
    }
    group.finish();
}

criterion_group!(benches, bench_nats);
criterion_main!(benches);
