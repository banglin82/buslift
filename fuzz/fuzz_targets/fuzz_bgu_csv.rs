//! Fuzz target for the Mendeley/BGU "RT Spoofing" MIL-STD-1553 CSV importer.
//!
//! Treats arbitrary bytes as (lossy) CSV text and asserts the importer never
//! panics on malformed headers, rows, or field values — range/format errors
//! must surface as a structured `ImportError`.

#![no_main]

use libfuzzer_sys::fuzz_target;
use milstd1553_sim::import::bgu::parse_bgu_csv;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let _ = parse_bgu_csv(&text);
});
