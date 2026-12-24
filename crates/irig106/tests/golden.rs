//! Golden-vector conformance tests for the Chapter 11 packet framing.
//!
//! Vectors are hand-built byte-for-byte against IRIG 106-23 Chapter 11
//! §11.2.1 (Figure 11-1 / Table 11-2). Checksums in the builder are computed
//! with arithmetic written independently of the library so the tests cross-check
//! the crate rather than restating its implementation.

use irig106::body::{IntraPacketHeader, PacketBody, data_type, parse_body};
use irig106::packet::{ChecksumType, IptsSource, SecondaryTimeFormat};
use irig106::secondary::SecondaryTime;
use irig106::{
    ChecksumKind, Irig106Error, PacketHeader, PacketReader, ReaderOptions, SYNC_PATTERN,
    SecondaryHeader,
};

const SECONDARY_PRESENT: u8 = 0b1000_0000;
const IPTS_FROM_SECONDARY: u8 = 0b0100_0000;
const CK_8: u8 = 0b01;
const CK_16: u8 = 0b10;
const CK_32: u8 = 0b11;

/// Independent 16-bit word sum (mod 2^16) over little-endian words.
fn word_sum16(bytes: &[u8]) -> u16 {
    bytes.as_chunks::<2>().0.iter().fold(0u16, |acc, c| {
        acc.wrapping_add(u16::from_le_bytes([c[0], c[1]]))
    })
}

/// Build a 24-byte primary header (§11.2.1.1) with a correct header checksum.
#[allow(clippy::too_many_arguments)]
fn build_header(
    channel_id: u16,
    packet_length: u32,
    data_length: u32,
    version: u8,
    sequence: u8,
    flags: u8,
    data_type: u8,
    rtc: u64,
) -> Vec<u8> {
    let mut h = Vec::with_capacity(24);
    h.extend_from_slice(&SYNC_PATTERN.to_le_bytes()); // 0..2
    h.extend_from_slice(&channel_id.to_le_bytes()); // 2..4
    h.extend_from_slice(&packet_length.to_le_bytes()); // 4..8
    h.extend_from_slice(&data_length.to_le_bytes()); // 8..12
    h.push(version); // 12
    h.push(sequence); // 13
    h.push(flags); // 14
    h.push(data_type); // 15
    h.extend_from_slice(&rtc.to_le_bytes()[..6]); // 16..22 (48-bit)
    let checksum = word_sum16(&h); // sum of the 11 words so far
    h.extend_from_slice(&checksum.to_le_bytes()); // 22..24
    h
}

/// Build a 12-byte secondary header (§11.2.1.2) with a correct checksum.
fn build_secondary(time: u64, reserved: u16) -> Vec<u8> {
    let mut s = Vec::with_capacity(12);
    s.extend_from_slice(&time.to_le_bytes()); // 0..8 (LSLW then MSLW)
    s.extend_from_slice(&reserved.to_le_bytes()); // 8..10
    let checksum = word_sum16(&s);
    s.extend_from_slice(&checksum.to_le_bytes()); // 10..12
    s
}

/// Append the correct trailer data checksum for `kind` over `region`.
fn push_data_checksum(out: &mut Vec<u8>, region: &[u8], kind: ChecksumType) {
    match kind {
        ChecksumType::None => {}
        ChecksumType::Eight => {
            let sum = region.iter().fold(0u8, |a, &b| a.wrapping_add(b));
            out.push(sum);
        }
        ChecksumType::Sixteen => {
            let mut sum = 0u16;
            for c in region.chunks(2) {
                let lo = u16::from(c[0]);
                let hi = c.get(1).map_or(0, |&b| u16::from(b) << 8);
                sum = sum.wrapping_add(lo | hi);
            }
            out.extend_from_slice(&sum.to_le_bytes());
        }
        ChecksumType::ThirtyTwo => {
            let mut sum = 0u32;
            for c in region.chunks(4) {
                let mut w = 0u32;
                for (i, &b) in c.iter().enumerate() {
                    w |= u32::from(b) << (8 * i);
                }
                sum = sum.wrapping_add(w);
            }
            out.extend_from_slice(&sum.to_le_bytes());
        }
    }
}

#[test]
fn header_checksum_matches_hand_computed_value() {
    // §11.2.1.1j: 16-bit arithmetic sum of the 11 header words preceding the
    // checksum. For sync 0xEB25, channel 0, len 24, data 0, version 1, the sum
    // is 0xEB25 + 0x0018 + 0x0001 = 0xEB3E.
    let header = build_header(0x0000, 24, 0, 0x01, 0x00, 0x00, 0x00, 0);
    let stored = u16::from_le_bytes([header[22], header[23]]);
    assert_eq!(stored, 0xEB3E);
    assert_eq!(
        PacketHeader::compute_header_checksum(&header).unwrap(),
        0xEB3E
    );
}

#[test]
fn minimal_valid_packet_header_round_trips() {
    // §11.2.1.1: minimal packet = header only, no secondary, no checksum.
    let packet = build_header(
        0x0123,
        24,
        0,
        0x09,
        0x07,
        0x00,
        data_type::TIME_FORMAT_1,
        0x00_0102_0304,
    );
    let header = PacketHeader::parse(&packet).unwrap();
    assert_eq!(header.channel_id, 0x0123);
    assert_eq!(header.packet_length, 24);
    assert_eq!(header.data_length, 0);
    assert_eq!(header.data_type_version, 0x09);
    assert_eq!(header.sequence_number, 0x07);
    assert_eq!(header.data_type, data_type::TIME_FORMAT_1);
    assert_eq!(header.rtc, 0x00_0102_0304);
    assert!(!header.flags.secondary_header_present());
    assert_eq!(header.flags.checksum_type(), ChecksumType::None);
    assert_eq!(header.flags.ipts_source(), IptsSource::PacketRtc);
}

#[test]
fn bad_sync_is_rejected() {
    let mut packet = build_header(1, 24, 0, 1, 0, 0, 0, 0);
    packet[0] = 0x00; // corrupt sync low byte
    packet[1] = 0x00;
    match PacketHeader::parse(&packet) {
        Err(Irig106Error::BadSync { found }) => assert_eq!(found, 0x0000),
        other => panic!("expected BadSync, got {other:?}"),
    }
}

#[test]
fn corrupt_header_checksum_is_rejected() {
    let mut packet = build_header(1, 24, 0, 1, 0, 0, 0, 0);
    packet[22] ^= 0xFF; // flip checksum bits
    match PacketHeader::parse(&packet) {
        Err(Irig106Error::BadChecksum { kind, .. }) => assert_eq!(kind, ChecksumKind::Header),
        other => panic!("expected header BadChecksum, got {other:?}"),
    }
    // Lenient parse ignores the checksum.
    assert!(PacketHeader::parse_unchecked(&packet).is_ok());
}

#[test]
fn packet_length_must_be_multiple_of_four() {
    let packet = build_header(1, 26, 0, 1, 0, 0, 0, 0);
    match PacketHeader::parse(&packet) {
        Err(Irig106Error::BadField { field, .. }) => assert_eq!(field, "packet length"),
        other => panic!("expected BadField, got {other:?}"),
    }
}

#[test]
fn packet_flags_decode_all_fields() {
    // §11.2.1.1g: secondary present + IPTS from secondary + IEEE-1588 + 16-bit.
    let flags = SECONDARY_PRESENT | IPTS_FROM_SECONDARY | (0b01 << 2) | CK_16;
    let packet = build_header(1, 24, 0, 1, 0, flags, 0, 0);
    // The checksum was computed for these flags, but the packet claims a
    // secondary header it does not contain; parse the header alone.
    let header = PacketHeader::parse(&packet).unwrap();
    assert!(header.flags.secondary_header_present());
    assert_eq!(header.flags.ipts_source(), IptsSource::SecondaryHeaderTime);
    assert_eq!(
        header.flags.secondary_time_format(),
        SecondaryTimeFormat::Ieee1588
    );
    assert_eq!(header.flags.checksum_type(), ChecksumType::Sixteen);
    assert!(!header.flags.data_overflow());
    assert!(!header.flags.rtc_sync_error());
}

#[test]
fn packet_with_secondary_header_ieee1588() {
    // Body is a single CSDW (4 bytes), no checksum.
    let body = [0xAA, 0xBB, 0xCC, 0xDD];
    let body_len = u32::try_from(body.len()).unwrap();
    let packet_len = 24 + 12 + body_len;
    let flags = SECONDARY_PRESENT | (0b01 << 2); // secondary present, IEEE-1588
    let mut packet = build_header(
        0x0007,
        packet_len,
        body_len,
        0x09,
        0x00,
        flags,
        data_type::MIL_STD_1553_FORMAT_1,
        0,
    );
    // IEEE-1588: seconds in MSLW (high 32), nanoseconds in LSLW (low 32).
    let time = (u64::from(0x1234_5678u32) << 32) | u64::from(0x0009_0807u32);
    packet.extend_from_slice(&build_secondary(time, 0));
    packet.extend_from_slice(&body);

    let mut reader = PacketReader::new(&packet);
    let pkt = reader.next().unwrap().unwrap();
    let sec: &SecondaryHeader = pkt.secondary_header().expect("secondary present");
    assert_eq!(
        sec.time,
        SecondaryTime::Ieee1588 {
            seconds: 0x1234_5678,
            nanoseconds: 0x0009_0807,
        }
    );
    assert_eq!(pkt.body(), &body);
    assert!(reader.next().is_none());
}

fn build_packet_with_checksum(kind: ChecksumType, ck_bits: u8) -> (Vec<u8>, Vec<u8>) {
    // Body = CSDW + 4 payload bytes. §11.2.1.4 requires the whole packet to be
    // a multiple of four bytes, so we add filler before the checksum and the
    // checksum covers body + filler.
    let body: Vec<u8> = vec![0x04, 0x03, 0x02, 0x01, 0x10, 0x20, 0x30, 0x40];
    let ck_len = kind.len_bytes();
    // 24 (header) + 8 (body) is already aligned; pad (ck_len) up to a multiple
    // of four.
    let filler_len = (4 - (ck_len % 4)) % 4;
    let mut region = body.clone();
    region.resize(region.len() + filler_len, 0u8);
    let packet_len = u32::try_from(24 + region.len() + ck_len).unwrap();
    let body_len = u32::try_from(body.len()).unwrap();
    let mut packet = build_header(
        0x0042,
        packet_len,
        body_len,
        0x09,
        0x00,
        ck_bits,
        data_type::MIL_STD_1553_FORMAT_1,
        0,
    );
    packet.extend_from_slice(&region);
    push_data_checksum(&mut packet, &region, kind);
    (packet, body)
}

#[test]
fn trailer_data_checksum_each_width() {
    for (kind, bits) in [
        (ChecksumType::Eight, CK_8),
        (ChecksumType::Sixteen, CK_16),
        (ChecksumType::ThirtyTwo, CK_32),
    ] {
        let (packet, body) = build_packet_with_checksum(kind, bits);
        let mut reader = PacketReader::new(&packet);
        let pkt = reader
            .next()
            .unwrap_or_else(|| panic!("{kind:?}: no packet"))
            .unwrap();
        assert_eq!(pkt.header().flags.checksum_type(), kind);
        assert_eq!(pkt.body(), body.as_slice(), "{kind:?} body");
        assert!(reader.next().is_none());
    }
}

#[test]
fn corrupt_data_checksum_is_rejected() {
    let (mut packet, _) = build_packet_with_checksum(ChecksumType::Sixteen, CK_16);
    let last = packet.len() - 1;
    packet[last] ^= 0xFF; // corrupt stored data checksum
    let mut reader = PacketReader::new(&packet);
    match reader.next() {
        Some(Err(Irig106Error::BadChecksum { kind, .. })) => assert_eq!(kind, ChecksumKind::Data),
        other => panic!("expected data BadChecksum, got {other:?}"),
    }
}

#[test]
fn lenient_options_ignore_checksums() {
    // A packet with a deliberately wrong data checksum still yields its body
    // when verification is disabled.
    let (mut packet, body) = build_packet_with_checksum(ChecksumType::Sixteen, CK_16);
    let last = packet.len() - 1;
    packet[last] ^= 0xFF;
    let options = ReaderOptions {
        verify_header_checksums: false,
        verify_data_checksum: false,
        recover_on_error: false,
    };
    let mut reader = PacketReader::with_options(&packet, options);
    let pkt = reader.next().unwrap().unwrap();
    assert_eq!(pkt.body(), body.as_slice());
}

#[test]
fn truncated_input_does_not_panic() {
    let (packet, _) = build_packet_with_checksum(ChecksumType::ThirtyTwo, CK_32);
    // Every prefix of a real packet must parse without panicking.
    for len in 0..packet.len() {
        // Drain; the only requirement is "no panic" and termination.
        let mut guard = 0;
        for item in PacketReader::new(&packet[..len]) {
            let _ = item;
            guard += 1;
            assert!(
                guard < 1000,
                "reader failed to terminate on truncated input"
            );
        }
    }
}

#[test]
fn two_packets_iterate_in_sequence() {
    let p1 = build_header(0x0001, 24, 0, 1, 0, 0, data_type::TIME_FORMAT_1, 0x10);
    let p2 = build_header(0x0002, 24, 0, 1, 1, 0, data_type::TIME_FORMAT_1, 0x20);
    let mut stream = p1.clone();
    stream.extend_from_slice(&p2);

    let headers: Vec<_> = PacketReader::new(&stream)
        .map(|r| r.unwrap().header().channel_id)
        .collect();
    assert_eq!(headers, vec![0x0001, 0x0002]);
}

#[test]
fn sync_recovery_skips_leading_garbage_and_corrupt_packets() {
    let good = build_header(0x00AB, 24, 0, 1, 0, 0, data_type::TIME_FORMAT_1, 0x55);

    // Leading garbage, then a packet whose checksum is corrupt, then a valid one.
    let mut corrupt = good.clone();
    corrupt[2] = 0xFF; // change channel id without fixing checksum -> bad checksum
    let mut stream = vec![0x00, 0x11, 0x22, 0x33];
    stream.extend_from_slice(&corrupt);
    stream.extend_from_slice(&good);

    let results: Vec<_> = PacketReader::new(&stream).collect();
    // First yielded item is the corrupt packet's error; recovery then yields
    // the good packet.
    assert!(matches!(results[0], Err(Irig106Error::BadChecksum { .. })));
    let recovered = results
        .iter()
        .find_map(|r| r.as_ref().ok())
        .expect("a valid packet after recovery");
    assert_eq!(recovered.header().channel_id, 0x00AB);
}

#[test]
fn parse_body_seams() {
    // Unparsed fallback for an unreserved data type (analog, 0x21).
    let analog = build_header(1, 24, 0, 1, 0, 0, 0x21, 0);
    let h = PacketHeader::parse(&analog).unwrap();
    match parse_body(&h, &[1, 2, 3]) {
        Ok(PacketBody::Unparsed { data_type, bytes }) => {
            assert_eq!(data_type, 0x21);
            assert_eq!(bytes, vec![1, 2, 3]);
        }
        other => panic!("expected Unparsed, got {other:?}"),
    }

    // The implemented data types decode into their typed bodies (exercised in
    // detail in tests/body.rs); here we only confirm the dispatch wiring.
    let ms1553 = build_header(1, 24, 0, 1, 0, 0, data_type::MIL_STD_1553_FORMAT_1, 0);
    let hdr = PacketHeader::parse(&ms1553).unwrap();
    assert!(matches!(
        parse_body(&hdr, &[0, 0, 0, 0]), // CSDW: zero messages
        Ok(PacketBody::Ms1553(_))
    ));

    let time = build_header(1, 24, 0, 1, 0, 0, data_type::TIME_FORMAT_1, 0);
    let hdr = PacketHeader::parse(&time).unwrap();
    assert!(matches!(
        parse_body(&hdr, &[0u8; 10]), // CSDW + three BCD words
        Ok(PacketBody::Time(_))
    ));

    let tmats = build_header(
        1,
        24,
        0,
        1,
        0,
        0,
        data_type::COMPUTER_GENERATED_FORMAT_1_TMATS,
        0,
    );
    let hdr = PacketHeader::parse(&tmats).unwrap();
    assert!(matches!(
        parse_body(&hdr, &[0, 0, 0, 0]), // CSDW only, empty setup record
        Ok(PacketBody::Tmats(_))
    ));

    // MIL-STD-1553 Format 2 (16PP194) decodes; a zero CSDW means no
    // transactions (§11.2.4.3a).
    let pp194 = build_header(
        1,
        24,
        0,
        1,
        0,
        0,
        data_type::MIL_STD_1553_FORMAT_2_16PP194,
        0,
    );
    let hdr = PacketHeader::parse(&pp194).unwrap();
    assert!(matches!(
        parse_body(&hdr, &[0, 0, 0, 0]),
        Ok(PacketBody::Ms1553Pp194(_))
    ));
}

#[test]
fn intra_packet_header_parses_timestamp_and_ipdh() {
    // §11.2.1.3b/c: 8-byte IPTS + a 4-byte IPDH (1553 BSW + gap words).
    let mut body = Vec::new();
    body.extend_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes());
    body.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);
    let (iph, consumed): (IntraPacketHeader, usize) = IntraPacketHeader::parse(&body, 4).unwrap();
    assert_eq!(iph.timestamp, 0x0102_0304_0506_0708);
    assert_eq!(iph.data_header, 0xDDCC_BBAA);
    assert_eq!(iph.data_header_len, 4);
    assert_eq!(consumed, 12);

    // Oversized IPDH is rejected, not panicked on.
    assert!(matches!(
        IntraPacketHeader::parse(&body, 5),
        Err(Irig106Error::Unsupported { .. })
    ));
    // Truncated IPTS is rejected.
    assert!(matches!(
        IntraPacketHeader::parse(&[0u8; 4], 0),
        Err(Irig106Error::Truncated { .. })
    ));
}
