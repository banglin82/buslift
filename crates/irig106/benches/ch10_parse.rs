//! Throughput benchmark for parsing an IRIG-106 Chapter 10 recording.
//!
//! Builds a synthetic recording with [`Ch10Writer`] (TMATS + time packet +
//! many 1553 Format-1 data packets) once, then measures two read paths over
//! the byte buffer:
//!
//! * `scan` — a single pass tallying packet/channel/time statistics
//!   ([`Ch10File::scan`], §10.6.2).
//! * `messages_1553` — full reframing of every 1553 message with absolute time
//!   ([`Ch10File::messages_1553`], §11.2.4.2).
//!
//! Run with `cargo bench -p irig106`.

use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use irig106::ms1553::{BlockStatusWord, Ms1553Message};
use irig106::{AbsoluteTime, Ch10File, Ch10Writer};

/// A representative BC-to-RT wire frame: command, two data words, status
/// (§4.3.3.6.1).
const FRAME: &[u16] = &[0x1984, 0x1111, 0x2222, 0x1800];

fn build_recording(packets: usize) -> Vec<u8> {
    let mut writer = Ch10Writer::new();
    writer.push_tmats(0x0000, 0, "G\\106:11;\r\n");
    writer.push_time_packet(0x0000, 100, AbsoluteTime::from_nanos(1_000_000_000_000));

    for i in 0..packets {
        let rtc = 1_000 + i as u64 * 200;
        let bus_b = i % 2 == 1;
        let channel = if bus_b { 0x0220 } else { 0x0210 };
        let msg = Ms1553Message {
            ipts: rtc,
            block_status: BlockStatusWord::build(bus_b, false, false),
            gap_times: 0,
            words: FRAME.to_vec(),
        };
        writer.push_ms1553_packet(
            channel,
            rtc,
            &[msg],
            Some(AbsoluteTime::from_nanos(
                1_000_000_000_000 + i128::from(rtc) * 100,
            )),
        );
    }
    writer.into_bytes()
}

fn bench_parse(c: &mut Criterion) {
    let recording = build_recording(1_000);

    let mut group = c.benchmark_group("ch10_parse");
    group.throughput(Throughput::Bytes(recording.len() as u64));

    group.bench_function("scan", |b| {
        b.iter(|| {
            let report = Ch10File::new(black_box(&recording)).scan();
            black_box(report.packet_count)
        });
    });

    group.bench_function("messages_1553", |b| {
        b.iter(|| {
            let messages = Ch10File::new(black_box(&recording)).messages_1553();
            black_box(messages.len())
        });
    });

    group.finish();
}

criterion_group!(benches, bench_parse);
criterion_main!(benches);
