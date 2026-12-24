//! Passive message-reconstruction state machine.
//!
//! The monitor consumes [`TimestampedWord`]s in capture order and emits a
//! normalized [`BmEvent`] stream. Because command and status words share an
//! identical sync (§4.3.3.5.1.1, §4.3.3.5.3.1), reconstruction is driven by
//! protocol context: the first command/status word starts a message, and the
//! command word's fields (T/R, subaddress/mode, word count) determine which
//! transfer format (§4.3.3.6) and how many words follow.
//!
//! Timing checks (§4.3.3.7–§4.3.3.9) use the fixed 20-bit-time word duration
//! at the 1 Mbit/s bus rate (§4.3.3.3, §4.3.3.4) to estimate word-end times
//! from the per-word capture timestamps.
//!
//! Bus A, bus B and unattributed traffic are reconstructed independently.
//!
//! Known limitation: RT-to-RT transfers (§4.3.3.6.3), which place two command
//! words back-to-back, are reconstructed on a best-effort basis; the second
//! command is treated as the start of a new message.

use milstd1553_codec::{decode_command, decode_data, decode_status, raw_parity_ok};
use milstd1553_core::{
    BusId, CommandWord, DataWord, Message, MessageType, StatusWord, SyncType, Timestamp,
    TimestampedMessage, TimestampedWord, TransmitReceive,
};
use milstd1553_validate::{
    Finding, Rule, ValidationReport, validate_message, validate_raw_word, validate_response_time,
};

use crate::event::{BmEvent, ErrorContext};

/// Word duration in nanoseconds: 20 bit-times at 1 Mbit/s (§4.3.3.3/§4.3.3.4).
const WORD_DURATION_NS: u64 = 20_000;

#[derive(Debug)]
enum State {
    Idle,
    /// Expecting `remaining` data words; if `expect_status`, a trailing
    /// status word follows (BC-to-RT and receive-mode-with-data).
    ReceivingData {
        remaining: u8,
        expect_status: bool,
    },
    /// Expecting a status word, after which `then_data` data words follow
    /// (RT-to-BC and transmit-mode-with-data).
    ExpectingStatus {
        then_data: u8,
    },
}

#[derive(Debug)]
struct Pending {
    message_type: MessageType,
    command: CommandWord,
    command_end: Timestamp,
    status: Option<StatusWord>,
    data: Vec<DataWord>,
    start: Timestamp,
    bus: BusId,
}

/// Reconstruction state of one bus channel.
#[derive(Debug)]
struct BusChannelState {
    state: State,
    pending: Option<Pending>,
    last_word_end: Option<Timestamp>,
}

/// End time of a word starting at `start`.
fn word_end(start: Timestamp) -> Timestamp {
    Timestamp::from_nanos(start.as_nanos().saturating_add(WORD_DURATION_NS))
}

/// Report for a word that does not fit where it appears in the protocol.
fn unexpected_word_report(tw: TimestampedWord) -> ValidationReport {
    let mut report = validate_raw_word(&tw.word);
    report.push(Finding::error(Rule::SyncCategory));
    report
}

/// Passive bus monitor (§4.4.4). Feed it words with [`BusMonitor::push`].
#[derive(Debug)]
pub struct BusMonitor {
    a: BusChannelState,
    b: BusChannelState,
    unknown: BusChannelState,
}

impl Default for BusMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl BusMonitor {
    /// Create a fresh, idle monitor.
    #[must_use]
    pub fn new() -> Self {
        Self {
            a: BusChannelState::new(),
            b: BusChannelState::new(),
            unknown: BusChannelState::new(),
        }
    }

    /// Feed one captured word; returns the events it produced.
    pub fn push(&mut self, tw: TimestampedWord) -> Vec<BmEvent> {
        let channel = match tw.bus {
            BusId::A => &mut self.a,
            BusId::B => &mut self.b,
            BusId::Unknown => &mut self.unknown,
        };
        channel.push(tw)
    }

    /// Abort any incomplete messages, e.g. at the end of a capture, and emit
    /// them flagged with [`Rule::MessageFormat`].
    pub fn flush(&mut self) -> Vec<BmEvent> {
        let mut events = Vec::new();
        for channel in [&mut self.a, &mut self.b, &mut self.unknown] {
            channel.abort_pending(&mut events);
        }
        events
    }
}

impl BusChannelState {
    fn new() -> Self {
        Self {
            state: State::Idle,
            pending: None,
            last_word_end: None,
        }
    }

    fn push(&mut self, tw: TimestampedWord) -> Vec<BmEvent> {
        let mut events = vec![BmEvent::WordObserved { word: tw }];

        // §4.4.1.1d: every word must satisfy odd parity. Flag, but keep the
        // traffic (do not discard malformed words).
        if !raw_parity_ok(&tw.word) {
            events.push(BmEvent::ValidationError {
                context: ErrorContext::Word,
                validation: validate_raw_word(&tw.word),
            });
        }

        match self.state {
            State::Idle => self.handle_idle(tw, &mut events),
            State::ReceivingData {
                remaining,
                expect_status,
            } => self.handle_receiving(tw, remaining, expect_status, &mut events),
            State::ExpectingStatus { then_data } => {
                self.handle_expecting_status(tw, then_data, &mut events);
            }
        }

        self.last_word_end = Some(word_end(tw.timestamp));
        events
    }

    fn handle_idle(&mut self, tw: TimestampedWord, events: &mut Vec<BmEvent>) {
        if tw.word.sync == SyncType::Data {
            // Orphan data word with no preceding command.
            events.push(BmEvent::ValidationError {
                context: ErrorContext::IncompleteMessage,
                validation: unexpected_word_report(tw),
            });
            return;
        }
        // Intermessage gap check from the previous message (§4.3.3.7).
        if let Some(end) = self.last_word_end {
            let gap = tw.timestamp.since(end);
            if gap > 0 {
                let report = milstd1553_validate::validate_intermessage_gap(gap);
                if !report.is_valid() {
                    events.push(BmEvent::GapViolation {
                        bus: tw.bus,
                        gap_ns: gap,
                    });
                }
            }
        }
        self.start_message(tw, events);
    }

    fn start_message(&mut self, tw: TimestampedWord, events: &mut Vec<BmEvent>) {
        let Ok(command) = decode_command(tw.word.value) else {
            return;
        };
        let command_end = word_end(tw.timestamp);
        let is_broadcast = command.is_broadcast();

        let mut pending = Pending {
            message_type: MessageType::BcToRt,
            command,
            command_end,
            status: None,
            data: Vec::new(),
            start: tw.timestamp,
            bus: tw.bus,
        };

        if let Some(mode) = command.mode_code() {
            if mode.requires_data_word() {
                if command.tr == TransmitReceive::Transmit {
                    pending.message_type = MessageType::ModeWithDataTransmit;
                    self.pending = Some(pending);
                    self.state = State::ExpectingStatus { then_data: 1 };
                } else {
                    pending.message_type = if is_broadcast {
                        MessageType::BroadcastModeWithData
                    } else {
                        MessageType::ModeWithDataReceive
                    };
                    self.pending = Some(pending);
                    self.state = State::ReceivingData {
                        remaining: 1,
                        expect_status: !is_broadcast,
                    };
                }
            } else if is_broadcast {
                // Broadcast mode without data: status suppressed (§4.3.3.6.7.3).
                pending.message_type = MessageType::BroadcastModeWithoutData;
                Self::complete(pending, events);
            } else {
                pending.message_type = MessageType::ModeWithoutData;
                self.pending = Some(pending);
                self.state = State::ExpectingStatus { then_data: 0 };
            }
            return;
        }

        // Ordinary data transfer.
        let count = command
            .word_count()
            .map_or(0, milstd1553_core::WordCount::get);
        if command.tr == TransmitReceive::Receive {
            pending.message_type = if is_broadcast {
                MessageType::BroadcastBcToRt
            } else {
                MessageType::BcToRt
            };
            self.pending = Some(pending);
            self.state = State::ReceivingData {
                remaining: count,
                expect_status: !is_broadcast,
            };
        } else {
            // Transmit: RT-to-BC (broadcast transmit is illegal and is flagged
            // by message validation).
            pending.message_type = MessageType::RtToBc;
            self.pending = Some(pending);
            self.state = State::ExpectingStatus { then_data: count };
        }
    }

    fn handle_receiving(
        &mut self,
        tw: TimestampedWord,
        remaining: u8,
        expect_status: bool,
        events: &mut Vec<BmEvent>,
    ) {
        if tw.word.sync != SyncType::Data {
            // Expected a data word but saw a command/status sync: the prior
            // message is truncated. Abort it and restart with this word.
            self.abort_pending(events);
            self.handle_idle(tw, events);
            return;
        }
        if let Some(p) = self.pending.as_mut() {
            p.data.push(decode_data(tw.word.value));
        }
        let left = remaining.saturating_sub(1);
        if left == 0 {
            if expect_status {
                self.state = State::ExpectingStatus { then_data: 0 };
            } else if let Some(p) = self.pending.take() {
                Self::complete(p, events);
                self.state = State::Idle;
            }
        } else {
            self.state = State::ReceivingData {
                remaining: left,
                expect_status,
            };
        }
    }

    fn handle_expecting_status(
        &mut self,
        tw: TimestampedWord,
        then_data: u8,
        events: &mut Vec<BmEvent>,
    ) {
        if tw.word.sync != SyncType::CommandStatus {
            // Expected a status word but saw a data word: protocol error.
            self.abort_pending(events);
            events.push(BmEvent::ValidationError {
                context: ErrorContext::IncompleteMessage,
                validation: unexpected_word_report(tw),
            });
            self.state = State::Idle;
            return;
        }

        // Response-time window measured from the end of the last word the RT
        // received before responding (§4.3.3.8/.9): the command word for a
        // transmit/mode transfer, or the final data word for a BC-to-RT
        // transfer. `last_word_end` is still the previous word's end here
        // because it is only advanced after this handler returns.
        if let Some(p) = self.pending.as_ref() {
            let reference = self.last_word_end.unwrap_or(p.command_end);
            let elapsed = tw.timestamp.since(reference);
            let report = validate_response_time(elapsed);
            if report
                .errors
                .iter()
                .any(|f| f.rule == Rule::ResponseTimeout)
            {
                events.push(BmEvent::ResponseTimeout {
                    bus: tw.bus,
                    elapsed_ns: elapsed,
                });
            } else if report
                .errors
                .iter()
                .any(|f| f.rule == Rule::ResponseTimeWindow)
            {
                // Response arrived, but outside the 4.0–12.0 µs window
                // (§4.3.3.8). Surface it rather than dropping it.
                events.push(BmEvent::ResponseTimeViolation {
                    bus: tw.bus,
                    elapsed_ns: elapsed,
                });
            }
        }

        if let Ok(status) = decode_status(tw.word.value)
            && let Some(p) = self.pending.as_mut()
        {
            p.status = Some(status);
        }

        if then_data == 0 {
            if let Some(p) = self.pending.take() {
                Self::complete(p, events);
            }
            self.state = State::Idle;
        } else {
            self.state = State::ReceivingData {
                remaining: then_data,
                expect_status: false,
            };
        }
    }

    fn abort_pending(&mut self, events: &mut Vec<BmEvent>) {
        if let Some(p) = self.pending.take() {
            let mut report = ValidationReport::new();
            report.push(Finding::error(Rule::MessageFormat));
            let message = Self::build_message(p);
            events.push(BmEvent::MessageObserved {
                message,
                validation: report,
            });
        }
        self.state = State::Idle;
    }

    fn complete(p: Pending, events: &mut Vec<BmEvent>) {
        let bus = p.bus;
        let start = p.start;
        let message = Message {
            message_type: p.message_type,
            command: p.command,
            command2: None,
            status: p.status,
            status2: None,
            data: p.data,
        };
        let validation = validate_message(&message);
        events.push(BmEvent::MessageObserved {
            message: TimestampedMessage {
                message,
                timestamp: start,
                bus,
            },
            validation,
        });
    }

    fn build_message(p: Pending) -> TimestampedMessage {
        TimestampedMessage {
            message: Message {
                message_type: p.message_type,
                command: p.command,
                command2: None,
                status: p.status,
                status2: None,
                data: p.data,
            },
            timestamp: p.start,
            bus: p.bus,
        }
    }
}
