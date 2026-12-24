//! Fuzz target for passive bus-monitor reconstruction and message validation
//! (§4.3.3).
//!
//! Interprets the input as a stream of timestamped words (7 bytes each: value,
//! flags, timestamp) and feeds it to [`BusMonitor`], re-validating every
//! reconstructed message and raw word. Neither layer may panic or overflow,
//! whatever the word order, sync, parity, bus or timing.

#![no_main]

use libfuzzer_sys::fuzz_target;
use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_core::{BusId, RawWord, SyncType, Timestamp, TimestampedWord};
use milstd1553_validate::{ValidationReport, validate_message, validate_raw_word};

fn touch_report(report: &ValidationReport) {
    let _ = report.is_valid();
    for finding in report.errors.iter().chain(&report.warnings) {
        let _ = finding.rule.paragraph();
        let _ = finding.rule.summary();
        let _ = finding.detail;
    }
}

fn word_from(chunk: &[u8]) -> TimestampedWord {
    let value = u16::from_le_bytes([chunk[0], chunk[1]]);
    let flags = chunk[2];
    let sync = if flags & 0x01 == 0 {
        SyncType::CommandStatus
    } else {
        SyncType::Data
    };
    let parity = flags & 0x02 != 0;
    let bus = match (flags >> 2) & 0x03 {
        0 => BusId::A,
        1 => BusId::B,
        _ => BusId::Unknown,
    };
    // Bounded so that adding a word time cannot overflow `u64`.
    let ticks = u32::from_le_bytes([chunk[3], chunk[4], chunk[5], chunk[6]]);
    let timestamp = Timestamp::from_nanos(u64::from(ticks) * 1_000);
    TimestampedWord::new(RawWord::new(sync, value, parity), timestamp, bus)
}

fuzz_target!(|data: &[u8]| {
    let mut monitor = BusMonitor::new();
    for chunk in data.chunks_exact(7) {
        let word = word_from(chunk);
        touch_report(&validate_raw_word(&word.word));

        for event in monitor.push(word) {
            match event {
                BmEvent::MessageObserved {
                    message,
                    validation,
                } => {
                    touch_report(&validation);
                    touch_report(&validate_message(&message.message));
                }
                BmEvent::ValidationError { validation, .. } => touch_report(&validation),
                other => {
                    let _ = format!("{other:?}");
                }
            }
        }
    }
});
