//! Fuzz target for the IRIG 106 Chapter 10 UDP streaming transport (§10.3.9).
//!
//! Exercises the transfer-header parser (Formats 1, 2 and 3), asserting that a
//! parsed header survives an encode/parse round trip, and feeds a sequence of
//! datagrams to the [`StreamReassembler`], running every reassembled packet
//! through the packet reader and body decoders. The input is split into
//! datagrams by a 2-byte little-endian length prefix each.

#![no_main]

use irig106::stream::{StreamReassembler, UdpTransferHeader};
use irig106::{PacketReader, ReaderOptions, parse_body};
use libfuzzer_sys::fuzz_target;

fn check_header_round_trip(data: &[u8]) {
    let Ok((header, len)) = UdpTransferHeader::parse(data) else {
        return;
    };
    assert_eq!(len, header.header_len());

    let mut encoded = Vec::new();
    header.encode(&mut encoded);
    assert_eq!(encoded.len(), len);
    let (reparsed, reparsed_len) =
        UdpTransferHeader::parse(&encoded).expect("encoded header must parse");
    assert_eq!(reparsed, header);
    assert_eq!(reparsed_len, len);
}

fn decode_packet(bytes: &[u8]) {
    // Lenient options reach the body decoders without valid checksums.
    let lenient = ReaderOptions {
        verify_header_checksums: false,
        verify_data_checksum: false,
        recover_on_error: true,
    };
    for reader in [
        PacketReader::new(bytes),
        PacketReader::with_options(bytes, lenient),
    ] {
        for packet in reader.filter_map(Result::ok) {
            let _ = parse_body(packet.header(), packet.body());
        }
    }
}

fuzz_target!(|data: &[u8]| {
    check_header_round_trip(data);

    let mut reassembler = StreamReassembler::new();
    let mut rest = data;
    while let [lo, hi, tail @ ..] = rest {
        let len = usize::from(u16::from_le_bytes([*lo, *hi])).min(tail.len());
        let (datagram, remaining) = tail.split_at(len);
        rest = remaining;

        check_header_round_trip(datagram);
        let _ = reassembler.push_datagram(datagram);
        for packet in reassembler.drain() {
            decode_packet(&packet);
        }
    }
});
