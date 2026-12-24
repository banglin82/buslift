//! Criterion benchmarks for the codec hot paths: word decode, parity, and the
//! encode→decode round trip (§4.3.3.5). These guard against performance
//! regressions in the per-word operations the bus monitor runs on every word.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use milstd1553_codec::{
    check_odd_parity, decode_command, decode_data, decode_status, encode_command, odd_parity_bit,
};
use milstd1553_core::{CommandWord, RemoteTerminalAddress, Subaddress, TransmitReceive};
use std::hint::black_box;

/// A spread of 16-bit values exercising different bit patterns.
fn sample_values() -> Vec<u16> {
    // Wrapping multiply stays in the u16 domain (no truncating cast); the odd
    // multiplier scatters the low bits across the range.
    (0u16..1024).map(|i| i.wrapping_mul(40_503)).collect()
}

fn bench_decode(c: &mut Criterion) {
    let values = sample_values();

    let mut group = c.benchmark_group("codec_decode");
    group.throughput(Throughput::Elements(values.len() as u64));

    group.bench_function("decode_command", |b| {
        b.iter(|| {
            for &v in &values {
                let _ = black_box(decode_command(black_box(v)));
            }
        });
    });

    group.bench_function("decode_status", |b| {
        b.iter(|| {
            for &v in &values {
                let _ = black_box(decode_status(black_box(v)));
            }
        });
    });

    group.bench_function("decode_data", |b| {
        b.iter(|| {
            for &v in &values {
                let _ = black_box(decode_data(black_box(v)));
            }
        });
    });

    group.finish();
}

fn bench_parity(c: &mut Criterion) {
    let values = sample_values();
    let mut group = c.benchmark_group("codec_parity");
    group.throughput(Throughput::Elements(values.len() as u64));
    group.bench_function("odd_parity_bit", |b| {
        b.iter(|| {
            for &v in &values {
                let _ = black_box(odd_parity_bit(black_box(v)));
            }
        });
    });
    group.bench_function("check_odd_parity", |b| {
        b.iter(|| {
            for &v in &values {
                let _ = black_box(check_odd_parity(black_box(v), black_box(true)));
            }
        });
    });
    group.finish();
}

fn bench_roundtrip(c: &mut Criterion) {
    let cmd = CommandWord::new(
        RemoteTerminalAddress::new(3).unwrap(),
        TransmitReceive::Receive,
        Subaddress::new(12).unwrap(),
        2,
    )
    .unwrap();
    c.bench_function("codec_command_encode_decode_roundtrip", |b| {
        b.iter(|| {
            let value = encode_command(black_box(&cmd));
            black_box(decode_command(value).unwrap())
        });
    });
}

criterion_group!(benches, bench_decode, bench_parity, bench_roundtrip);
criterion_main!(benches);
