//! Throughput benchmarks for IRIG-106 Chapter 10 recording and streaming
//! paths.
//!
//! `ch10_parse` builds a synthetic recording with [`Ch10Writer`] (TMATS + time packet +
//! many 1553 Format-1 data packets) once, then measures two read paths over
//! the byte buffer:
//!
//! * `scan` — a single pass tallying packet/channel/time statistics
//!   ([`Ch10File::scan`], §10.6.2).
//! * `messages_1553` — full reframing of every 1553 message with absolute time
//!   ([`Ch10File::messages_1553`], §11.2.4.2).
//!
//! `ch10_write` serializes 1553 packets, `ch10_stream_reassemble` reassembles
//! UDP datagrams (§10.3.9), and `arinc429_body_parse` decodes an ARINC 429
//! body (§11.2.8).
//!
//! Run with `cargo bench -p irig106`.

use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use irig106::ms1553::{BlockStatusWord, Ms1553Message};
use irig106::stream::F3_HEADER_LEN;
use irig106::{
    AbsoluteTime, Ch10File, Ch10Writer, PacketWriter, StreamReassembler, UdpTransferHeader,
};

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

fn bench_write(c: &mut Criterion) {
    let messages: Vec<Ms1553Message> = (0..1_000u64)
        .map(|i| Ms1553Message {
            ipts: 1_000 + i * 200,
            block_status: BlockStatusWord::build(i % 2 == 1, false, false),
            gap_times: 0,
            words: FRAME.to_vec(),
        })
        .collect();

    let mut group = c.benchmark_group("ch10_write");
    group.throughput(Throughput::Elements(messages.len() as u64));
    group.bench_function("ms1553_packets", |b| {
        b.iter(|| {
            let mut writer = Ch10Writer::new();
            for msg in black_box(&messages) {
                writer.push_ms1553_packet(0x0210, msg.ipts, std::slice::from_ref(msg), None);
            }
            black_box(writer.into_bytes())
        });
    });
    group.finish();
}

/// Whole Chapter 11 packets with a `body_len`-byte body.
fn chapter11_packets(count: u64, body_len: usize) -> Vec<Vec<u8>> {
    (0..count)
        .map(|rtc| PacketWriter::new(0x0210, 0x19, rtc, vec![0x5A; body_len]).to_vec())
        .collect()
}

fn datagram(header: UdpTransferHeader, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(header.header_len() + payload.len());
    header.encode(&mut out);
    out.extend_from_slice(payload);
    out
}

fn format1_full(packets: &[Vec<u8>]) -> Vec<Vec<u8>> {
    packets
        .chunks(8)
        .zip(0u32..)
        .map(|(chunk, udp_seq)| {
            datagram(UdpTransferHeader::Format1Full { udp_seq }, &chunk.concat())
        })
        .collect()
}

fn format1_segmented(packets: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let mut udp_seq = 0;
    let mut out = Vec::new();
    for (packet, channel_seq) in packets.iter().zip((0..=u8::MAX).cycle()) {
        for (segment, chunk) in packet.chunks(1024).enumerate() {
            let header = UdpTransferHeader::Format1Segmented {
                udp_seq,
                channel_id: 0x0210,
                channel_seq,
                segment_offset: u32::try_from(segment * 1024).unwrap(),
            };
            out.push(datagram(header, chunk));
            udp_seq += 1;
        }
    }
    out
}

fn format3_packed(packets: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let first_packet = u16::try_from(F3_HEADER_LEN).unwrap();
    packets
        .concat()
        .chunks(1400)
        .zip(0u32..)
        .map(|(chunk, datagram_seq)| {
            let header = UdpTransferHeader::Format3 {
                src_id_len: 0,
                // Only the first datagram is needed to lock on.
                pkt_start_offset: if datagram_seq == 0 { first_packet } else { 0 },
                datagram_seq,
                src_id: 0,
            };
            datagram(header, chunk)
        })
        .collect()
}

fn reassemble(datagrams: &[Vec<u8>]) -> usize {
    let mut reassembler = StreamReassembler::new();
    let mut packets = 0;
    for d in datagrams {
        reassembler.push_datagram(d).unwrap();
        packets += reassembler.drain().count();
    }
    packets
}

fn bench_stream(c: &mut Criterion) {
    let small = chapter11_packets(256, 64);
    let large = chapter11_packets(64, 4096);
    let cases = [
        ("format1_full", format1_full(&small), small.len()),
        ("format1_segmented", format1_segmented(&large), large.len()),
        ("format3_packed", format3_packed(&small), small.len()),
    ];

    let mut group = c.benchmark_group("ch10_stream_reassemble");
    for (name, datagrams, expected) in &cases {
        assert_eq!(reassemble(datagrams), *expected, "{name}");
        let bytes: usize = datagrams.iter().map(Vec::len).sum();
        group.throughput(Throughput::Bytes(bytes as u64));
        group.bench_function(*name, |b| {
            b.iter(|| reassemble(black_box(datagrams)));
        });
    }
    group.finish();
}

#[cfg(feature = "arinc429")]
fn bench_arinc429_body(c: &mut Criterion) {
    const MESSAGES: u32 = 512;

    // CSDW (message count), then an intra-packet header and word per message.
    let mut body = MESSAGES.to_le_bytes().to_vec();
    for i in 0..MESSAGES {
        body.extend_from_slice(&(0x0028_u32 | 1 << 21).to_le_bytes());
        body.extend_from_slice(&i.wrapping_mul(0x9E37_79B9).to_le_bytes());
    }
    let parsed = irig106::Arinc429Body::parse(&body).unwrap();
    assert_eq!(parsed.messages.len(), MESSAGES as usize);

    let mut group = c.benchmark_group("arinc429_body_parse");
    group.throughput(Throughput::Elements(u64::from(MESSAGES)));
    group.bench_function("messages_512", |b| {
        b.iter(|| irig106::Arinc429Body::parse(black_box(&body)).unwrap());
    });
    group.finish();
}

#[cfg(not(feature = "arinc429"))]
fn bench_arinc429_body(_: &mut Criterion) {}

criterion_group!(
    benches,
    bench_parse,
    bench_write,
    bench_stream,
    bench_arinc429_body
);
criterion_main!(benches);
