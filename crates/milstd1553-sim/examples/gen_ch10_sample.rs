//! Regenerate the committed IRIG 106 Chapter 10 sample packet.
//!
//! Run with `cargo run -p milstd1553-sim --example gen_ch10_sample`. The
//! packet is built from the standards-derived golden wire vectors so it stays
//! consistent with the rest of the test data. It is a *self-generated*,
//! structurally valid Format-1 packet — not a flight recording (see
//! `testdata/README.md`).

use std::path::Path;

use milstd1553_sim::golden;
use milstd1553_sim::import::ch10::{Ch10Message, encode_ch10_1553_format1};

fn main() -> std::io::Result<()> {
    let messages = vec![
        Ch10Message {
            timestamp_ns: 1_000_000,
            words: golden::bc_to_rt().wire,
            rt_to_rt: false,
        },
        Ch10Message {
            timestamp_ns: 2_000_000,
            words: golden::rt_to_bc().wire,
            rt_to_rt: false,
        },
        Ch10Message {
            timestamp_ns: 3_000_000,
            words: golden::rt_to_rt().wire,
            rt_to_rt: true,
        },
        Ch10Message {
            timestamp_ns: 4_000_000,
            words: golden::mode_commands()[0].wire.clone(),
            rt_to_rt: false,
        },
    ];

    let packet = encode_ch10_1553_format1(0, &messages);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/ch10/sample.c10");
    std::fs::create_dir_all(path.parent().expect("parent dir"))?;
    std::fs::write(&path, &packet)?;
    println!("wrote {} bytes to {}", packet.len(), path.display());
    Ok(())
}
