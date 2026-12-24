//! Message-level validators. MIL-STD-1553C §4.3.3.6.

use milstd1553_core::{CommandWord, Message, MessageType, StatusWord, TransmitReceive};

use crate::finding::{Finding, Rule, ValidationReport};
use crate::word::{validate_command_word, validate_status_word};

/// Validate a reconstructed message against its declared transfer format
/// (§4.3.3.6) and validate its constituent words.
#[must_use]
pub fn validate_message(msg: &Message) -> ValidationReport {
    let mut report = validate_command_word(&msg.command);
    if let Some(cmd2) = &msg.command2 {
        report.merge(validate_command_word(cmd2));
    }
    if let Some(status) = &msg.status {
        report.merge(validate_status_word(status));
    }
    if let Some(status2) = &msg.status2 {
        report.merge(validate_status_word(status2));
    }

    match msg.message_type {
        MessageType::BcToRt => check_bc_to_rt(msg, &mut report),
        MessageType::RtToBc => check_rt_to_bc(msg, &mut report),
        MessageType::ModeWithoutData => check_mode_without_data(msg, &mut report),
        MessageType::ModeWithDataTransmit | MessageType::ModeWithDataReceive => {
            check_mode_with_data(msg, &mut report);
        }
        MessageType::RtToRt | MessageType::BroadcastRtToRt => check_rt_to_rt(msg, &mut report),
        MessageType::BroadcastBcToRt
        | MessageType::BroadcastModeWithoutData
        | MessageType::BroadcastModeWithData => check_broadcast(msg, &mut report),
        // `MessageType` is `#[non_exhaustive]`; future formats are flagged
        // as unrecognized rather than silently accepted.
        _ => report.push(Finding::error(Rule::MessageFormat)),
    }

    report
}

/// BC-to-RT transfer (§4.3.3.6.1): receive command, status, N data words.
fn check_bc_to_rt(msg: &Message, report: &mut ValidationReport) {
    if msg.command.tr != TransmitReceive::Receive || msg.command.is_mode_command() {
        report.push(Finding::error(Rule::MessageFormat));
    }
    if msg.status.is_none() {
        report.push(Finding::error(Rule::MessageFormat));
    }
    check_status_address(msg.status.as_ref(), msg.command, report);
    check_data_count(msg, report);
}

/// RT-to-BC transfer (§4.3.3.6.2): transmit command, status, N data words.
fn check_rt_to_bc(msg: &Message, report: &mut ValidationReport) {
    if msg.command.tr != TransmitReceive::Transmit || msg.command.is_mode_command() {
        report.push(Finding::error(Rule::MessageFormat));
    }
    if msg.status.is_none() {
        report.push(Finding::error(Rule::MessageFormat));
    }
    check_status_address(msg.status.as_ref(), msg.command, report);
    check_data_count(msg, report);
}

/// Mode command without data word (§4.3.3.6.4): mode command, no data words.
fn check_mode_without_data(msg: &Message, report: &mut ValidationReport) {
    if !msg.command.is_mode_command() {
        report.push(Finding::error(Rule::MessageFormat));
    }
    if msg.status.is_none() {
        report.push(Finding::error(Rule::MessageFormat));
    }
    check_status_address(msg.status.as_ref(), msg.command, report);
    if !msg.data.is_empty() {
        report.push(
            Finding::error(Rule::WordCountMismatch)
                .with_detail(i64::try_from(msg.data.len()).unwrap_or(i64::MAX)),
        );
    }
}

/// Mode command with data word (§4.3.3.6.5/.6): mode command, exactly 1 data word.
fn check_mode_with_data(msg: &Message, report: &mut ValidationReport) {
    if !msg.command.is_mode_command() {
        report.push(Finding::error(Rule::MessageFormat));
    }
    if msg.status.is_none() {
        report.push(Finding::error(Rule::MessageFormat));
    }
    check_status_address(msg.status.as_ref(), msg.command, report);
    if msg.data.len() != 1 {
        report.push(
            Finding::error(Rule::WordCountMismatch)
                .with_detail(i64::try_from(msg.data.len()).unwrap_or(i64::MAX)),
        );
    }
}

/// RT-to-RT transfer (§4.3.3.6.3): receive command to A, transmit command to B.
fn check_rt_to_rt(msg: &Message, report: &mut ValidationReport) {
    match &msg.command2 {
        Some(cmd2) => {
            if msg.command.tr != TransmitReceive::Receive || cmd2.tr != TransmitReceive::Transmit {
                report.push(Finding::error(Rule::MessageFormat));
            }
            if msg.command.word_count() != cmd2.word_count() {
                report.push(Finding::error(Rule::WordCountMismatch));
            }
            // `status` is the transmitting RT's, `status2` the receiving RT's.
            check_status_address(msg.status.as_ref(), *cmd2, report);
            if msg.message_type == MessageType::BroadcastRtToRt {
                if msg.status2.is_some() {
                    report.push(Finding::error(Rule::BroadcastStatusSuppressed));
                }
            } else {
                check_status_address(msg.status2.as_ref(), msg.command, report);
            }
        }
        None => report.push(Finding::error(Rule::MessageFormat)),
    }
    check_data_count(msg, report);
}

/// Broadcast transfers (§4.3.3.6.7): status word must be suppressed (§4.3.3.6.7.1).
fn check_broadcast(msg: &Message, report: &mut ValidationReport) {
    if msg.status.is_some() {
        report.push(Finding::error(Rule::BroadcastStatusSuppressed));
    }
    match msg.message_type {
        // Broadcast BC-to-RT carries the command's declared data word count.
        MessageType::BroadcastBcToRt => check_data_count(msg, report),
        // Mode command with data carries exactly one data word (§4.3.3.6.5).
        MessageType::BroadcastModeWithData if msg.data.len() != 1 => {
            report.push(
                Finding::error(Rule::WordCountMismatch)
                    .with_detail(i64::try_from(msg.data.len()).unwrap_or(i64::MAX)),
            );
        }
        // Mode command without data carries no data words (§4.3.3.6.4).
        MessageType::BroadcastModeWithoutData if !msg.data.is_empty() => {
            report.push(
                Finding::error(Rule::WordCountMismatch)
                    .with_detail(i64::try_from(msg.data.len()).unwrap_or(i64::MAX)),
            );
        }
        _ => {}
    }
}

/// A status word must carry the address of the RT that was commanded
/// (§4.3.3.5.3.2).
fn check_status_address(
    status: Option<&StatusWord>,
    command: CommandWord,
    report: &mut ValidationReport,
) {
    if let Some(status) = status
        && status.rt_address != command.rt_address
    {
        report.push(Finding::error(Rule::StatusAddressMismatch));
    }
}

/// Verify `data.len()` matches the command word's declared data word count
/// (§4.3.3.6, §4.4.3.6).
fn check_data_count(msg: &Message, report: &mut ValidationReport) {
    if let Some(wc) = msg.command.word_count()
        && usize::from(wc.get()) != msg.data.len()
    {
        report.push(
            Finding::error(Rule::WordCountMismatch)
                .with_detail(i64::try_from(msg.data.len()).unwrap_or(i64::MAX)),
        );
    }
}
