//! Fuzz target for the IRIG 106 Chapter 11 ARINC 429 (`0x38`) body parser.
//!
//! Feeds arbitrary bytes directly to [`Arinc429Body::parse`] and to
//! [`parse_body`] with data type `0x38`, bypassing the framing layer so the
//! ARINC 429 body decoder is exercised on hostile input in isolation. The
//! library contract is that no input may panic, index out of bounds, or fail to
//! terminate (e.g. a hostile message count). Decoded results have every
//! per-message accessor touched, including the ARINC 429 word field accessors.

#![no_main]

use irig106::body::arinc429::Arinc429Body;
use irig106::{PacketBody, PacketHeader, parse_body};
use libfuzzer_sys::fuzz_target;

fn touch_body(body: &Arinc429Body) {
    let _ = body.message_count;
    for message in &body.messages {
        let _ = message.gap_time;
        let _ = message.bus_speed;
        let _ = message.parity_error;
        let _ = message.format_error;
        let _ = message.bus_num;
        let word = message.word;
        let _ = word.raw();
        let _ = word.label();
        let _ = word.sdi();
        let _ = word.ssm_bits();
        let _ = word.sign_bit();
        let _ = word.data_field();
        let _ = word.parity_bit();
        let _ = word.check_parity();
    }
}

fuzz_target!(|data: &[u8]| {
    // Direct body parser on arbitrary bytes.
    if let Ok(body) = Arinc429Body::parse(data) {
        touch_body(&body);
    }

    // parse_body dispatch for data type 0x38. A synthetic primary header with
    // no secondary header is sufficient to reach the body decoder.
    let mut bytes = [0u8; 24];
    bytes[0..2].copy_from_slice(&0xEB25u16.to_le_bytes()); // sync
    bytes[4..8].copy_from_slice(&24u32.to_le_bytes()); // valid packet length
    bytes[15] = 0x38; // ARINC 429 Format 0 data type
    if let Ok(header) = PacketHeader::parse_unchecked(&bytes) {
        if let Ok(PacketBody::Arinc429(body)) = parse_body(&header, data) {
            touch_body(&body);
        }
    }
});
