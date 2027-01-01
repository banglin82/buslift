//! Criterion benchmarks for the built-in offload sinks writing to memory.

use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use milstd1553_core::{
    BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord,
    Subaddress, Timestamp, TimestampedMessage, TransmitReceive,
};
use milstd1553_offload::{Batcher, Ch10Sink, JsonlSink, NormalizedEvent, Sink};
use milstd1553_validate::validate_message;

const EVENTS: u64 = 1024;

fn event(i: u64) -> NormalizedEvent {
    let addr = RemoteTerminalAddress::new(u8::try_from(i % 8 + 1).unwrap()).unwrap();
    let cmd = CommandWord::new(
        addr,
        TransmitReceive::Receive,
        Subaddress::new(12).unwrap(),
        2,
    )
    .unwrap();
    let message = Message::new(MessageType::BcToRt, cmd)
        .with_status(StatusWord::nominal(addr))
        .with_data(vec![DataWord::new(0x1111), DataWord::new(0x2222)]);
    let report = validate_message(&message);
    let timestamped = TimestampedMessage {
        message,
        timestamp: Timestamp::from_nanos(i * 200_000),
        bus: if i.is_multiple_of(2) {
            BusId::A
        } else {
            BusId::B
        },
    };
    NormalizedEvent::from_message("bench", &timestamped, &report)
}

/// Send every event, then flush.
fn drive(sink: &mut impl Sink, events: &[NormalizedEvent]) {
    for ev in events {
        sink.send(black_box(ev)).unwrap();
    }
    sink.flush().unwrap();
}

fn bench_sinks(c: &mut Criterion) {
    let events: Vec<NormalizedEvent> = (0..EVENTS).map(event).collect();

    let mut group = c.benchmark_group("offload_sinks");
    group.throughput(Throughput::Elements(EVENTS));

    group.bench_function("jsonl_sink", |b| {
        b.iter(|| {
            let mut out = Vec::new();
            drive(&mut JsonlSink::new(&mut out), &events);
            black_box(out.len())
        });
    });

    group.bench_function("ch10_sink", |b| {
        b.iter(|| {
            let mut out = Vec::new();
            drive(&mut Ch10Sink::new(&mut out), &events);
            black_box(out.len())
        });
    });

    group.bench_function("batched_jsonl_sink", |b| {
        b.iter(|| {
            let mut out = Vec::new();
            drive(&mut Batcher::new(JsonlSink::new(&mut out), 64), &events);
            black_box(out.len())
        });
    });

    #[cfg(feature = "arrow")]
    group.bench_function("arrow_ipc_sink", |b| {
        b.iter(|| {
            let mut sink = milstd1553_offload::ArrowIpcSink::try_new(Vec::new()).unwrap();
            drive(&mut sink, &events);
            black_box(sink.finish().unwrap().len())
        });
    });

    #[cfg(feature = "parquet")]
    group.bench_function("parquet_sink", |b| {
        b.iter(|| {
            let mut sink = milstd1553_offload::ParquetSink::try_new(Vec::new()).unwrap();
            drive(&mut sink, &events);
            black_box(sink.finish().unwrap().len())
        });
    });

    group.finish();
}

criterion_group!(benches, bench_sinks);
criterion_main!(benches);
