//! Regenerate the committed synthetic IRIG-106 Chapter 10 ARINC 429 recording.
//!
//! Run with `cargo run -p irig106 --example gen_arinc429_sample`.
//!
//! Builds a small, structurally valid recording that [`irig106::Ch10File`] (and
//! `buslift ch10-info`) can read back: a TMATS setup record first (§10.6.2), a
//! recurring time packet (§11.2.1.2), then two ARINC 429 Format-0 data packets
//! (§11.2.8, data type `0x38`) on two ARINC channels, carrying a handful of
//! messages with known labels, bus speeds, and error flags.
//!
//! It is a *self-generated*, structurally valid recording — NOT a flight/range
//! capture (see `testdata/README.md`).

use std::path::Path;

use irig106::body::data_type;
use irig106::{AbsoluteTime, Ch10Writer, ChecksumType, PacketWriter};

/// Recorder channel carrying the first ARINC 429 bus group (§11.2.1.1b).
const CHANNEL_A429_1: u16 = 0x0310;
/// Recorder channel carrying the second ARINC 429 bus group.
const CHANNEL_A429_2: u16 = 0x0320;
/// Channel carrying setup/time packets (channel 0 by convention).
const CHANNEL_CONTROL: u16 = 0x0000;

/// A minimal but well-formed TMATS G/R-record (§10.6.1, Chapter 9).
const TMATS: &str = "G\\106:11;\r\nG\\DSI\\N:1;\r\nR-1\\ID:A429;\r\n";

/// Build a 4-byte ARINC 429 intra-packet header (§11.2.8.2, Table 11-32).
fn iph(
    gap_time: u32,
    high_speed: bool,
    parity_error: bool,
    format_error: bool,
    bus_num: u8,
) -> u32 {
    let mut h = gap_time & 0x000F_FFFF;
    if high_speed {
        h |= 1 << 21;
    }
    if parity_error {
        h |= 1 << 22;
    }
    if format_error {
        h |= 1 << 23;
    }
    h | (u32::from(bus_num) << 24)
}

/// An ARINC 429 word carrying `label` (conventional octal) with correct odd
/// parity (§2.4.6); the rest of the payload is left zero.
fn word_for_label(label: u8) -> u32 {
    // On the wire the low byte is the bit-reversed label (§2.1.4).
    let on_wire = u32::from(label.reverse_bits());
    // Bit 32 (MSB) is set so the total number of ones is odd (§2.4.6).
    if on_wire.count_ones() % 2 == 0 {
        on_wire | (1 << 31)
    } else {
        on_wire
    }
}

/// Assemble an ARINC 429 Format-0 body (§11.2.8): CSDW + per-message IPH+word.
fn arinc429_body(messages: &[(u32, u32)]) -> Vec<u8> {
    let count = u32::try_from(messages.len()).expect("message count fits u32");
    let mut body = (count & 0xFFFF).to_le_bytes().to_vec();
    for (header, word) in messages {
        body.extend_from_slice(&header.to_le_bytes());
        body.extend_from_slice(&word.to_le_bytes());
    }
    body
}

/// Append an ARINC 429 packet to `out` with a valid 16-bit data checksum so the
/// strict-policy reader accepts it.
fn push_arinc429_packet(out: &mut Vec<u8>, channel_id: u16, rtc: u64, body: Vec<u8>) {
    PacketWriter::new(channel_id, data_type::ARINC_429_FORMAT_0, rtc, body)
        .with_checksum(ChecksumType::Sixteen)
        .write_to(out);
}

fn main() -> std::io::Result<()> {
    let mut writer = Ch10Writer::new();
    // §10.6.2: a recording opens with a TMATS setup record and a time packet.
    writer.push_tmats(CHANNEL_CONTROL, 0, TMATS);
    writer.push_time_packet(
        CHANNEL_CONTROL,
        1_000,
        AbsoluteTime::from_nanos(1_000_000_000_000),
    );
    let mut bytes = writer.into_bytes();

    // Channel 1: three messages, two distinct labels, high-speed bus 0.
    push_arinc429_packet(
        &mut bytes,
        CHANNEL_A429_1,
        10_000,
        arinc429_body(&[
            (iph(0x10, true, false, false, 0), word_for_label(0o203)),
            (iph(0x20, true, false, false, 0), word_for_label(0o204)),
            (iph(0x30, true, true, false, 0), word_for_label(0o203)),
        ]),
    );

    // Channel 2: two messages, low-speed bus 1, one flagging a format error.
    push_arinc429_packet(
        &mut bytes,
        CHANNEL_A429_2,
        20_000,
        arinc429_body(&[
            (iph(0x40, false, false, false, 1), word_for_label(0o310)),
            (iph(0x50, false, false, true, 1), word_for_label(0o107)),
        ]),
    );

    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/ch10/arinc429_sample.ch10");
    std::fs::create_dir_all(path.parent().expect("parent dir"))?;
    std::fs::write(&path, &bytes)?;
    println!("wrote {} bytes to {}", bytes.len(), path.display());
    Ok(())
}
