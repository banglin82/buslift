//! Criterion benchmarks for per-event offload routing/filtering overhead.
//!
//! Measures the cost the `RouterSink`/`FilterSink` wrappers add on top of a
//! no-op inner sink, so we can tell wrapper overhead apart from sink I/O.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use milstd1553_core::{
    BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord,
    Subaddress, Timestamp, TimestampedMessage, TransmitReceive,
};
use milstd1553_offload::{FilterSink, NormalizedEvent, RouterSink, Sink, SinkError, StreamKey};
use milstd1553_validate::validate_message;
use std::hint::black_box;

/// A sink that does nothing, isolating wrapper overhead from real I/O.
struct NullSink;
impl Sink for NullSink {
    fn send(&mut self, _: &NormalizedEvent) -> Result<(), SinkError> {
        Ok(())
    }
}

fn event(rt: u8) -> NormalizedEvent {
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
        bus: if rt.is_multiple_of(2) {
            BusId::A
        } else {
            BusId::B
        },
    };
    NormalizedEvent::from_message("bench", &tmsg, &report)
}

fn bench_routing(c: &mut Criterion) {
    // A capture spread across 8 RTs, two buses.
    let events: Vec<NormalizedEvent> = (0..1024)
        .map(|i| event(u8::try_from(i % 8 + 1).unwrap()))
        .collect();

    let mut group = c.benchmark_group("offload_routing");
    group.throughput(Throughput::Elements(events.len() as u64));

    group.bench_function("router_by_rt", |b| {
        b.iter(|| {
            let mut router = RouterSink::by(StreamKey::RtAddress, |_key: &str| Ok(NullSink));
            for ev in &events {
                router.send(black_box(ev)).unwrap();
            }
            black_box(router.route_count())
        });
    });

    group.bench_function("filter_by_rt", |b| {
        b.iter(|| {
            let mut filter = FilterSink::new(NullSink, |e: &NormalizedEvent| e.rt_address == 3);
            for ev in &events {
                filter.send(black_box(ev)).unwrap();
            }
        });
    });

    group.finish();
}

criterion_group!(benches, bench_routing);
criterion_main!(benches);
