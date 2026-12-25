//! Throughput benchmarks for the ARINC 429 word codec and value decoders
//! (§2.4).
//!
//! Run with `cargo bench -p arinc-429`.

use std::hint::black_box;

use arinc_429::engineering::ParameterDef;
use arinc_429::ssm::WordKind;
use arinc_429::{Arinc429Word, bcd, bnr, discrete};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};

const WORDS: u32 = 1024;

/// Deterministic, well-mixed words.
fn words() -> Vec<Arinc429Word> {
    (0..WORDS)
        .map(|i| Arinc429Word::from_u32(i.wrapping_mul(0x9E37_79B9)).with_correct_parity())
        .collect()
}

/// Words whose data field holds five valid BCD digits, so decoding succeeds.
fn bcd_words() -> Vec<Arinc429Word> {
    (0..WORDS)
        .map(|i| {
            let n = i * 77 % 80_000;
            let digits = (n % 10)
                | (n / 10 % 10) << 4
                | (n / 100 % 10) << 8
                | (n / 1000 % 10) << 12
                | (n / 10_000) << 16;
            Arinc429Word::from_u32(digits << 10).with_correct_parity()
        })
        .collect()
}

fn bench_word(c: &mut Criterion) {
    let words = words();
    let bytes: Vec<[u8; 4]> = words.iter().map(|w| w.to_le_bytes()).collect();

    let mut group = c.benchmark_group("arinc429_word");
    group.throughput(Throughput::Elements(u64::from(WORDS)));

    group.bench_function("from_le_bytes_and_accessors", |b| {
        b.iter(|| {
            for &raw in black_box(&bytes) {
                let word = Arinc429Word::from_le_bytes(raw);
                black_box((
                    word.label(),
                    word.sdi(),
                    word.data_field(),
                    word.sign_bit(),
                    word.ssm_bits(),
                    word.parity_bit(),
                ));
            }
        });
    });

    group.bench_function("check_parity", |b| {
        b.iter(|| {
            black_box(&words)
                .iter()
                .filter(|w| w.check_parity())
                .count()
        });
    });

    group.bench_function("with_correct_parity", |b| {
        b.iter(|| {
            for word in black_box(&words) {
                black_box(word.with_correct_parity());
            }
        });
    });

    group.finish();
}

fn bench_decode(c: &mut Criterion) {
    let words = words();
    let bcd_words = bcd_words();
    let bnr_def = ParameterDef::bnr_from_max(28, 11, 180.0, Some("deg")).unwrap();
    let bcd_def = ParameterDef::new(WordKind::Bcd, 29, 11, 0.01, true, Some("nmi")).unwrap();

    let mut group = c.benchmark_group("arinc429_decode");
    group.throughput(Throughput::Elements(u64::from(WORDS)));

    group.bench_function("bnr_decode_raw", |b| {
        b.iter(|| {
            for &word in black_box(&words) {
                black_box(bnr::decode_raw(word));
            }
        });
    });

    group.bench_function("bnr_decode", |b| {
        b.iter(|| {
            for &word in black_box(&words) {
                black_box(bnr::decode(word, black_box(&bnr_def)).ok());
            }
        });
    });

    group.bench_function("bcd_decode_raw", |b| {
        b.iter(|| {
            for &word in black_box(&bcd_words) {
                black_box(bcd::decode_raw(word).ok());
            }
        });
    });

    group.bench_function("bcd_decode", |b| {
        b.iter(|| {
            for &word in black_box(&bcd_words) {
                black_box(bcd::decode(word, black_box(&bcd_def)).ok());
            }
        });
    });

    group.bench_function("discrete_decode_raw", |b| {
        b.iter(|| {
            for &word in black_box(&words) {
                black_box(discrete::decode_raw(word));
            }
        });
    });

    group.bench_function("discrete_extract", |b| {
        b.iter(|| {
            for &word in black_box(&words) {
                black_box(discrete::extract(word, black_box(13), black_box(20)).ok());
            }
        });
    });

    group.finish();
}

criterion_group!(benches, bench_word, bench_decode);
criterion_main!(benches);
