//! Regenerate the committed multi-packet IRIG-106 Chapter 10 recording.
//!
//! Run with `cargo run -p milstd1553-sim --example gen_ch10_recording`.
//!
//! Unlike the legacy `gen_ch10_sample` (a single bare 1553 data packet), this
//! builds a *whole recording* with [`irig106::Ch10Writer`] that
//! [`irig106::Ch10File`] (and the `buslift ch10-info` / `replay-ch10` commands)
//! can read back: a TMATS setup record first (§10.6.2), a recurring time packet
//! (§11.2.1.2), then several MIL-STD-1553 Format-1 data packets (§11.2.4.2)
//! spread across bus A and bus B — including an RT-to-RT transfer (§4.3.3.6.3)
//! and a message flagged in error (§11.2.4.2c2, Figure 11-20).
//!
//! The 1553 wire words come from the standards-derived golden vectors
//! (`milstd1553-sim::golden`) so the recording stays consistent with the rest
//! of the test data. It is a *self-generated*, structurally valid recording —
//! not a flight/range capture (see `testdata/README.md`).

use std::path::Path;

use irig106::ms1553::{BlockStatusWord, Ms1553Message};
use irig106::{AbsoluteTime, Ch10Writer};
use milstd1553_sim::golden;

/// Recorder channel carrying bus A traffic (§11.2.1.1b).
const CHANNEL_BUS_A: u16 = 0x0210;
/// Recorder channel carrying bus B traffic.
const CHANNEL_BUS_B: u16 = 0x0220;
/// Channel carrying setup/time packets (channel 0 by convention).
const CHANNEL_CONTROL: u16 = 0x0000;

/// A minimal but well-formed TMATS G/R-record (§10.6.1, Chapter 9).
const TMATS: &str = "G\\106:11;\r\nG\\DSI\\N:1;\r\nR-1\\ID:BUS-A;\r\n";

fn ms1553(
    rtc: u64,
    bus_b: bool,
    rt_to_rt: bool,
    message_error: bool,
    words: Vec<u16>,
) -> Ms1553Message {
    Ms1553Message {
        ipts: rtc,
        block_status: BlockStatusWord::build(bus_b, rt_to_rt, message_error),
        gap_times: 0,
        words,
    }
}

fn main() -> std::io::Result<()> {
    let mut writer = Ch10Writer::new();

    // §10.6.2: a recording opens with a TMATS setup record, then a time packet
    // that anchors the relative time counter to absolute time.
    writer.push_tmats(CHANNEL_CONTROL, 0, TMATS);
    let epoch = AbsoluteTime::from_nanos(1_000_000_000_000);
    writer.push_time_packet(CHANNEL_CONTROL, 1_000, epoch);

    // Bus A: a BC-to-RT transfer and an RT-to-RT transfer (§4.3.3.6.1/.3).
    let bc = golden::bc_to_rt();
    writer.push_ms1553_packet(
        CHANNEL_BUS_A,
        10_000,
        &[ms1553(10_000, false, false, false, bc.wire.clone())],
        Some(AbsoluteTime::from_nanos(1_000_000_001_000)),
    );

    let rr = golden::rt_to_rt();
    writer.push_ms1553_packet(
        CHANNEL_BUS_A,
        20_000,
        &[ms1553(20_000, false, true, false, rr.wire.clone())],
        Some(AbsoluteTime::from_nanos(1_000_000_002_000)),
    );

    // Bus B: an RT-to-BC transfer and a message flagged in error (the block
    // status Message Error bit is set, §11.2.4.2c2).
    let tb = golden::rt_to_bc();
    writer.push_ms1553_packet(
        CHANNEL_BUS_B,
        30_000,
        &[ms1553(30_000, true, false, false, tb.wire.clone())],
        Some(AbsoluteTime::from_nanos(1_000_000_003_000)),
    );

    let errored = golden::bc_to_rt();
    writer.push_ms1553_packet(
        CHANNEL_BUS_B,
        40_000,
        &[ms1553(40_000, true, false, true, errored.wire)],
        Some(AbsoluteTime::from_nanos(1_000_000_004_000)),
    );

    let bytes = writer.into_bytes();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/ch10/sample.ch10");
    std::fs::create_dir_all(path.parent().expect("parent dir"))?;
    std::fs::write(&path, &bytes)?;
    println!("wrote {} bytes to {}", bytes.len(), path.display());
    Ok(())
}
