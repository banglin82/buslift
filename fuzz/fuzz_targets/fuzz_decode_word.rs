//! Fuzz target for the codec word-decode paths (§4.3.3.5).
//!
//! Asserts the no-panic library contract: arbitrary 16-bit information fields,
//! sync categories, and parity bits must decode to `Ok`/`Err` without
//! panicking, overflowing, or hanging. Where a command/status word decodes
//! cleanly, re-encoding it must reproduce the original value (round-trip
//! invariant).

#![no_main]

use libfuzzer_sys::fuzz_target;
use milstd1553_codec::{
    check_odd_parity, decode_command, decode_command_word, decode_data, decode_status,
    decode_status_word, encode_command, encode_status, odd_parity_bit,
};
use milstd1553_core::{RawWord, SyncType};

fuzz_target!(|data: &[u8]| {
    if data.len() < 2 {
        return;
    }
    let value = u16::from_le_bytes([data[0], data[1]]);
    let sync = if data.get(2).copied().unwrap_or(0) & 1 == 0 {
        SyncType::CommandStatus
    } else {
        SyncType::Data
    };
    let parity = data.get(3).copied().unwrap_or(0) & 1 == 1;
    let raw = RawWord::new(sync, value, parity);

    // Raw value-level decoders must never panic.
    let _ = decode_data(value);
    let _ = check_odd_parity(value, parity);
    let _ = odd_parity_bit(value);

    // Sync-aware decoders must never panic.
    let _ = decode_command_word(&raw);
    let _ = decode_status_word(&raw);

    // Round-trip invariant: a value that decodes as a command/status word must
    // re-encode to the same 16 bits.
    if let Ok(cmd) = decode_command(value) {
        assert_eq!(encode_command(&cmd), value, "command re-encode mismatch");
    }
    if let Ok(status) = decode_status(value) {
        assert_eq!(encode_status(&status), value, "status re-encode mismatch");
    }
});
