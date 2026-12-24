//! Criterion benchmark for passive bus-monitor message reconstruction
//! (§4.3.3.6). Feeds a long stream of timestamped words through the monitor
//! and measures reconstruction throughput.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use milstd1553_bm::BusMonitor;
use milstd1553_codec::{raw_from_command, raw_from_data, raw_from_status};
use milstd1553_core::{
    BusId, CommandWord, DataWord, RemoteTerminalAddress, StatusWord, Subaddress, Timestamp,
    TimestampedWord, TransmitReceive,
};
use std::hint::black_box;

/// Build a stream of `n` back-to-back BC-to-RT transactions (cmd + 2 data +
/// status), each on a different RT, spaced so the monitor closes each message.
fn bc_to_rt_stream(n: usize) -> Vec<TimestampedWord> {
    let mut words = Vec::with_capacity(n * 4);
    let mut t = 0u64;
    for i in 0..n {
        let rt = RemoteTerminalAddress::new(u8::try_from(i % 30 + 1).unwrap()).unwrap();
        let cmd = CommandWord::new(
            rt,
            TransmitReceive::Receive,
            Subaddress::new(12).unwrap(),
            2,
        )
        .unwrap();
        let status = StatusWord::nominal(rt);
        let push = |w, t| TimestampedWord::new(w, Timestamp::from_nanos(t), BusId::A);
        words.push(push(raw_from_command(&cmd), t));
        words.push(push(raw_from_data(DataWord::new(0x1111)), t + 20_000));
        words.push(push(raw_from_data(DataWord::new(0x2222)), t + 40_000));
        words.push(push(raw_from_status(&status), t + 66_000));
        t += 200_000;
    }
    words
}

fn bench_reconstruct(c: &mut Criterion) {
    let stream = bc_to_rt_stream(512);
    let mut group = c.benchmark_group("bm_reconstruct");
    group.throughput(Throughput::Elements(stream.len() as u64));
    group.bench_function("bc_to_rt_512", |b| {
        b.iter(|| {
            let mut bm = BusMonitor::new();
            let mut sink = 0usize;
            for w in &stream {
                sink += black_box(bm.push(black_box(*w)).len());
            }
            black_box(sink)
        });
    });
    group.finish();
}

criterion_group!(benches, bench_reconstruct);
criterion_main!(benches);
