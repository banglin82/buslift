//! Fuzz target for the IRIG 106 Chapter 11 data-type body parsers.
//!
//! Feeds arbitrary bytes directly to each per-type body parser
//! ([`Ms1553Body`], [`TimeBody`], [`TmatsBody`]) and to [`parse_body`] for every
//! data type, bypassing the framing layer so the body decoders are exercised on
//! hostile input in isolation. The library contract is that no input may panic,
//! index out of bounds, or fail to terminate (e.g. a hostile 1553 message
//! count). Decoded results have all accessors touched.

#![no_main]

use irig106::body::ms1553::Ms1553Body;
use irig106::body::ms1553_fmt2::Ms1553Format2Body;
use irig106::body::time_pkt::TimeBody;
use irig106::body::tmats::TmatsBody;
use irig106::{parse_body, PacketBody, PacketHeader};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Direct body parsers on arbitrary bytes.
    if let Ok(body) = Ms1553Body::parse(data) {
        for message in &body.messages {
            let _ = message.block_status.any_error();
            let _ = message.block_status.bus();
            let _ = message.gap_times.gap1_tenths_us();
            let _ = message.gap_times.gap2_tenths_us();
        }
    }
    if let Ok(body) = Ms1553Format2Body::parse(data) {
        for txn in &body.transactions {
            let _ = txn.status.any_error();
            for word in txn.pp194_words() {
                let _ = word.bus_id();
                let _ = word.gap_code();
                let _ = word.manchester_error();
                let _ = word.parity_error();
                let _ = word.data_word();
                let _ = word.riu_address();
                let _ = word.riu_subaddress();
            }
        }
    }
    if let Ok(time) = TimeBody::parse(data) {
        let _ = time.time.nanos_of_day();
    }
    if let Ok(tmats) = TmatsBody::parse(data) {
        let _ = tmats.attributes();
        let _ = tmats.channel_data_sources();
    }

    // parse_body dispatch across every data type. The first byte (if any)
    // selects the data type so the fuzzer can reach each decoder; the rest is
    // the body. A synthetic header with no secondary header is sufficient.
    if let Some((&data_type, rest)) = data.split_first() {
        let mut bytes = [0u8; 24];
        bytes[0..2].copy_from_slice(&0xEB25u16.to_le_bytes()); // sync
        bytes[4..8].copy_from_slice(&24u32.to_le_bytes()); // valid packet length
        bytes[15] = data_type; // data type selector
        if let Ok(header) = PacketHeader::parse_unchecked(&bytes) {
            if let Ok(parsed) = parse_body(&header, rest) {
                if let PacketBody::Unparsed { bytes, .. } = parsed {
                    let _ = bytes.len();
                }
            }
        }
    }
});
