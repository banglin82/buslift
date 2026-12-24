//! Encode throughput of each [`PayloadEncoding`].

use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use milstd1553_core::{
    BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord,
    Subaddress, Timestamp, TimestampedMessage, TransmitReceive,
};
use milstd1553_offload::{NormalizedEvent, PayloadEncoding};
use milstd1553_validate::validate_message;

const EVENTS: u64 = 1024;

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

fn bench_encode(c: &mut Criterion) {
    let events: Vec<NormalizedEvent> = (0..EVENTS).map(event).collect();

    let mut group = c.benchmark_group("payload_encode");
    group.throughput(Throughput::Elements(EVENTS));
    for encoding in [
        PayloadEncoding::Json,
        PayloadEncoding::Cbor,
        PayloadEncoding::Protobuf,
    ] {
        let size = encoding.encode(&events[0]).unwrap().len();
        eprintln!("{encoding}: {size} bytes per event");
        group.bench_function(encoding.to_string(), |b| {
            b.iter(|| {
                for event in &events {
                    black_box(encoding.encode(black_box(event)).unwrap());
                }
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_encode);
criterion_main!(benches);
