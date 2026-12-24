//! Fuzz target for the IRIG 106 Chapter 10 1553 Format 1 binary importer.
//!
//! The Ch.10 importer parses untrusted on-the-wire bytes (CSDW → intra-packet
//! headers → 16-bit words), so it is the highest-risk parser in the workspace.
//! This target asserts it never panics, overflows, or hangs on arbitrary input
//! and always returns a structured `Ok`/`Err`.

#![no_main]

use libfuzzer_sys::fuzz_target;
use milstd1553_sim::import::ch10::parse_ch10_1553_format1;

fuzz_target!(|data: &[u8]| {
    let _ = parse_ch10_1553_format1(data);
});
