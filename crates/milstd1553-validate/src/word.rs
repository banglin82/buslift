//! Word-level validators. MIL-STD-1553C §4.4.1.1, §4.3.3.5.

use milstd1553_codec::check_odd_parity;
use milstd1553_core::{CommandWord, RawWord, StatusWord, SyncType, TransmitReceive};

use crate::finding::{Finding, Rule, ValidationReport};

/// Validate the minimum word criteria a terminal must enforce (§4.4.1.1).
///
/// We can check the criteria observable from decoded metadata: the parity
/// must be odd (§4.4.1.1d, §4.3.3.5.1.6). Manchester-code and sync-waveform
/// validity (§4.4.1.1a–b) are physical-layer properties asserted by the
/// adapter; we trust the reported [`SyncType`] and parity bit.
#[must_use]
pub fn validate_raw_word(raw: &RawWord) -> ValidationReport {
    let mut report = ValidationReport::new();
    if !check_odd_parity(raw.value, raw.parity) {
        report.push(Finding::error(Rule::OddParity));
    }
    report
}

/// Validate that a raw word may be interpreted as a command/status word,
/// i.e. it carries the command/status sync (§4.4.1.1a, §4.3.3.5.1.1).
#[must_use]
pub fn validate_command_status_sync(raw: &RawWord) -> ValidationReport {
    let mut report = ValidationReport::new();
    if raw.sync != SyncType::CommandStatus {
        report.push(Finding::error(Rule::SyncCategory));
    }
    report
}

/// Validate the structure of a decoded command word (§4.3.3.5.1).
///
/// Checks mode-code direction (§4.3.3.5.1.7 / TABLE I), reserved mode codes
/// (§4.3.3.5.1.7.10/.17), broadcast permissibility (TABLE I), and the
/// illegal "broadcast transmit" form (§4.3.3.6.7).
#[must_use]
pub fn validate_command_word(cmd: &CommandWord) -> ValidationReport {
    use milstd1553_core::ModeFunction;

    let mut report = ValidationReport::new();

    if let Some(mode) = cmd.mode_code() {
        // Reserved mode codes must not be used (§4.3.3.5.1.7.10/.17).
        if mode.function() == ModeFunction::Reserved {
            report
                .push(Finding::error(Rule::ReservedModeCode).with_detail(i64::from(mode.value())));
        }
        // T/R bit must match the direction mandated by TABLE I.
        if let Some(expected) = mode.expected_tr()
            && expected != cmd.tr
        {
            report.push(Finding::error(Rule::ModeCodeDirection));
        }
        // Broadcast may only be applied to mode codes that permit it.
        if cmd.is_broadcast() && !mode.broadcast_allowed() {
            report.push(Finding::error(Rule::BroadcastNotAllowedForMode));
        }
    } else if cmd.is_broadcast() && cmd.tr == TransmitReceive::Transmit {
        // A broadcast that asks an RT to transmit would put multiple RTs on
        // the bus at once; no such transfer format exists (§4.3.3.6.7).
        report.push(Finding::error(Rule::IllegalBroadcastTransmit));
    }

    report
}

/// Validate the structure of a decoded status word (§4.3.3.5.3).
///
/// The instrumentation bit (§4.3.3.5.3.4) and reserved bits 12–14
/// (§4.3.3.5.3.6) "shall always be logic zero".
#[must_use]
pub fn validate_status_word(status: &StatusWord) -> ValidationReport {
    let mut report = ValidationReport::new();
    if status.instrumentation {
        report.push(Finding::error(Rule::InstrumentationBitZero));
    }
    if !status.reserved_bits_clear() {
        report.push(Finding::error(Rule::ReservedStatusBitsZero));
    }
    report
}
