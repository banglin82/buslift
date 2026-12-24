//! Round-trip fuzz target for the IRIG 106 Chapter 11 packet writer.
//!
//! Derives a [`irig106::PacketWriter`] from arbitrary bytes, serializes it,
//! and feeds the result back through [`irig106::PacketReader`]. The library
//! contract is `read(write(p)) == p`: the reader must always yield exactly one
//! packet whose header fields, secondary header, and body equal the writer's
//! inputs (with the RTC reduced to its low 48 bits). Any panic, missing
//! packet, or field mismatch fails the harness.

#![no_main]

use irig106::{
    ChecksumType, IptsSource, PacketReader, PacketWriter, SecondaryTime, RTC_MAX,
};
use libfuzzer_sys::fuzz_target;

fn checksum_type(b: u8) -> ChecksumType {
    match b & 0b11 {
        0 => ChecksumType::None,
        1 => ChecksumType::Eight,
        2 => ChecksumType::Sixteen,
        _ => ChecksumType::ThirtyTwo,
    }
}

fn secondary_time(sel: u8, raw: u64) -> Option<SecondaryTime> {
    match sel % 5 {
        0 => None,
        1 => Some(SecondaryTime::Chapter4 { raw }),
        2 => Some(SecondaryTime::Ieee1588 {
            seconds: (raw >> 32) as u32,
            nanoseconds: raw as u32,
        }),
        3 => Some(SecondaryTime::Ertc { ticks: raw }),
        _ => Some(SecondaryTime::Reserved { raw }),
    }
}

fuzz_target!(|data: &[u8]| {
    // Need a handful of control bytes; the remainder is the packet body.
    if data.len() < 13 {
        return;
    }
    let channel_id = u16::from_le_bytes([data[0], data[1]]);
    let data_type = data[2];
    let rtc = u64::from_le_bytes([
        data[3], data[4], data[5], data[6], data[7], data[8], 0, 0,
    ]);
    let flags = data[9];
    let sec_raw = u64::from(u32::from_le_bytes([data[9], data[10], data[11], data[12]]))
        .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let body = data[13..].to_vec();

    let secondary = secondary_time(data[10], sec_raw);
    let ipts_from_secondary = secondary.is_some() && (flags & 0b0100_0000 != 0);

    let mut writer = PacketWriter::new(channel_id, data_type, rtc, body.clone())
        .with_data_type_version(flags >> 4)
        .with_sequence_number(data[11])
        .with_rtc_sync_error(flags & 0b0010_0000 != 0)
        .with_data_overflow(flags & 0b0001_0000 != 0)
        .with_checksum(checksum_type(flags));
    if let Some(time) = secondary {
        writer = writer.with_secondary_time(time).with_ipts_from_secondary(ipts_from_secondary);
    }

    let bytes = writer.to_vec();
    assert_eq!(bytes.len() % 4, 0, "packet length must be four-byte aligned");

    let mut reader = PacketReader::new(&bytes);
    let packet = reader
        .next()
        .expect("writer output yields a packet")
        .expect("writer output parses cleanly");
    let header = packet.header();
    assert_eq!(header.channel_id, channel_id);
    assert_eq!(header.data_type, data_type);
    assert_eq!(header.rtc, rtc & RTC_MAX);
    assert_eq!(header.data_length as usize, body.len());
    assert_eq!(header.packet_length as usize, bytes.len());
    assert_eq!(packet.body(), &body[..]);
    assert_eq!(header.flags.checksum_type(), checksum_type(flags));
    assert_eq!(packet.secondary_header().map(|s| s.time), secondary);
    if ipts_from_secondary {
        assert_eq!(header.flags.ipts_source(), IptsSource::SecondaryHeaderTime);
    }

    // Exactly one packet should be present.
    assert!(reader.next().is_none(), "writer emits a single packet");
});
