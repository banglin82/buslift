//! Criterion benchmarks for the public-dataset importers (CSV) and the IRIG
//! 106 Chapter 10 binary importer. Measures parse throughput on inputs scaled
//! up from the committed `testdata/` fixtures.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use milstd1553_sim::import::{
    bgu::parse_bgu_csv,
    ch10::{Ch10Message, encode_ch10_1553_format1, parse_ch10_1553_format1},
    isot::parse_isot_csv,
};
use std::hint::black_box;

const ISOT: &str = include_str!("../../../testdata/isot/sample.csv");
const BGU: &str = include_str!("../../../testdata/bgu/sample.csv");

/// Scale a CSV fixture up to `copies` of its data rows, preserving comment
/// lines and the single header row.
fn scale_csv(src: &str, copies: usize) -> (String, usize) {
    let mut header = Vec::new();
    let mut data = Vec::new();
    let mut seen_header = false;
    for line in src.lines() {
        if line.starts_with('#') {
            header.push(line);
        } else if !seen_header {
            header.push(line);
            seen_header = true;
        } else {
            data.push(line);
        }
    }
    let mut out = header.join("\n");
    out.push('\n');
    for _ in 0..copies {
        for row in &data {
            out.push_str(row);
            out.push('\n');
        }
    }
    (out, data.len() * copies)
}

/// A scaled Chapter 10 1553 Format 1 packet with `n` BC-to-RT messages.
fn scale_ch10(n: usize) -> (Vec<u8>, usize) {
    let msgs: Vec<Ch10Message> = (0..n)
        .map(|i| Ch10Message {
            timestamp_ns: u64::try_from(i).unwrap() * 1_000,
            // command word (RT = i mod 32, recv, sa 12, count 2) + 2 data words.
            words: vec![
                0x1800 | (u16::try_from(i % 32).unwrap() << 11),
                0x1111,
                0x2222,
            ],
            rt_to_rt: false,
        })
        .collect();
    (encode_ch10_1553_format1(1, &msgs), n)
}

fn bench_import(c: &mut Criterion) {
    let (isot, isot_rows) = scale_csv(ISOT, 256);
    let (bgu, bgu_rows) = scale_csv(BGU, 256);
    let (ch10, ch10_msgs) = scale_ch10(512);

    // Sanity: the scaled inputs parse before we measure them.
    assert_eq!(parse_isot_csv(&isot).unwrap().len(), isot_rows);
    assert_eq!(parse_bgu_csv(&bgu).unwrap().len(), bgu_rows);
    assert_eq!(parse_ch10_1553_format1(&ch10).unwrap().len(), ch10_msgs);

    let mut group = c.benchmark_group("import");

    group.throughput(Throughput::Elements(isot_rows as u64));
    group.bench_function("isot_csv", |b| {
        b.iter(|| black_box(parse_isot_csv(black_box(&isot)).unwrap().len()));
    });

    group.throughput(Throughput::Elements(bgu_rows as u64));
    group.bench_function("bgu_csv", |b| {
        b.iter(|| black_box(parse_bgu_csv(black_box(&bgu)).unwrap().len()));
    });

    group.throughput(Throughput::Elements(ch10_msgs as u64));
    group.bench_function("ch10_format1", |b| {
        b.iter(|| black_box(parse_ch10_1553_format1(black_box(&ch10)).unwrap().len()));
    });

    group.finish();
}

criterion_group!(benches, bench_import);
criterion_main!(benches);
