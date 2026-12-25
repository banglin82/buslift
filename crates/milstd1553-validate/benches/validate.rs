//! Throughput benchmarks for word and message validation (§4.3.3).
//!
//! Run with `cargo bench -p milstd1553-validate`.

use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use milstd1553_codec::{raw_from_command, raw_from_data};
use milstd1553_core::{
    CommandWord, DataWord, Message, MessageType, RawWord, RemoteTerminalAddress, StatusWord,
    Subaddress, TransmitReceive,
};
use milstd1553_validate::{validate_message, validate_raw_word};

const COUNT: usize = 1024;

fn rt(addr: u8) -> RemoteTerminalAddress {
    RemoteTerminalAddress::new(addr).unwrap()
}

fn command(addr: u8, tr: TransmitReceive, subaddress: u8, count: u8) -> CommandWord {
    CommandWord::new(rt(addr), tr, Subaddress::new(subaddress).unwrap(), count).unwrap()
}

fn data(n: u16) -> Vec<DataWord> {
    (0..n).map(DataWord::new).collect()
}

/// Valid and invalid examples of the common transfer formats.
fn samples() -> Vec<Message> {
    use TransmitReceive::{Receive, Transmit};

    let bc_to_rt = Message::new(MessageType::BcToRt, command(3, Receive, 12, 4))
        .with_status(StatusWord::nominal(rt(3)))
        .with_data(data(4));
    let rt_to_bc = Message::new(MessageType::RtToBc, command(5, Transmit, 2, 8))
        .with_status(StatusWord::nominal(rt(5)))
        .with_data(data(8));
    let mut rt_to_rt =
        Message::new(MessageType::RtToRt, command(7, Receive, 2, 2)).with_data(data(2));
    rt_to_rt.command2 = Some(command(9, Transmit, 3, 2));
    rt_to_rt.status = Some(StatusWord::nominal(rt(9)));
    rt_to_rt.status2 = Some(StatusWord::nominal(rt(7)));
    let broadcast =
        Message::new(MessageType::BroadcastBcToRt, command(31, Receive, 5, 2)).with_data(data(2));
    let mode = Message::new(MessageType::ModeWithoutData, command(10, Transmit, 0, 2))
        .with_status(StatusWord::nominal(rt(10)));

    // Short data, a status from a broadcast, and a reserved mode code.
    let short = bc_to_rt.clone().with_data(data(1));
    let broadcast_with_status = broadcast.clone().with_status(StatusWord::nominal(rt(3)));
    let reserved_mode = Message::new(MessageType::ModeWithoutData, command(10, Transmit, 0, 10))
        .with_status(StatusWord::nominal(rt(10)));

    vec![
        bc_to_rt,
        rt_to_bc,
        rt_to_rt,
        broadcast,
        mode,
        short,
        broadcast_with_status,
        reserved_mode,
    ]
}

fn bench_message(c: &mut Criterion) {
    let messages: Vec<Message> = samples().into_iter().cycle().take(COUNT).collect();

    let mut group = c.benchmark_group("validate_message");
    group.throughput(Throughput::Elements(COUNT as u64));
    group.bench_function("mixed_1024", |b| {
        b.iter(|| {
            for message in black_box(&messages) {
                black_box(validate_message(message));
            }
        });
    });
    group.finish();
}

fn bench_raw_word(c: &mut Criterion) {
    // Mostly good words; every eighth has its parity flipped.
    let words: Vec<RawWord> = (0..u16::try_from(COUNT).unwrap())
        .map(|i| {
            let mut word = if i % 2 == 0 {
                raw_from_data(DataWord::new(i.wrapping_mul(0x9E37)))
            } else {
                raw_from_command(&command(3, TransmitReceive::Receive, 12, 4))
            };
            if i % 8 == 0 {
                word.parity = !word.parity;
            }
            word
        })
        .collect();

    let mut group = c.benchmark_group("validate_raw_word");
    group.throughput(Throughput::Elements(COUNT as u64));
    group.bench_function("mixed_1024", |b| {
        b.iter(|| {
            for word in black_box(&words) {
                black_box(validate_raw_word(word));
            }
        });
    });
    group.finish();
}

criterion_group!(benches, bench_message, bench_raw_word);
criterion_main!(benches);
