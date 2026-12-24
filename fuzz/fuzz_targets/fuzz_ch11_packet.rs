//! Fuzz target for the IRIG 106 Chapter 11 packet reader.
//!
//! Drives [`irig106::PacketReader`] over arbitrary bytes. The library contract
//! is that no input — however malformed or truncated — may panic, index out of
//! bounds, or fail to terminate. The harness exhaustively drains the iterator
//! and touches every accessor on each yielded packet.

#![no_main]

use irig106::{parse_body, PacketReader};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for result in PacketReader::new(data) {
        if let Ok(packet) = result {
            let header = packet.header();
            let _ = header.flags.checksum_type();
            let _ = header.flags.secondary_time_format();
            let _ = packet.secondary_header();
            let body = packet.body();
            // Body dispatch must also be panic-free on arbitrary bodies.
            let _ = parse_body(header, body);
        }
    }
});
