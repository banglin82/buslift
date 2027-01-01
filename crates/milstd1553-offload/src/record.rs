//! Versioned, normalized output record for downstream processing.
//!
//! This is the schema other systems consume. It preserves the raw words even
//! when decoding/validation fails, so malformed traffic is never discarded
//! (a core requirement). The shape mirrors the documented example event; see
//! `docs/schema/normalized-event.schema.json`.

use milstd1553_codec::{encode_command, encode_data, encode_status};
use milstd1553_core::{Message, MessageType, TimestampedMessage};
use milstd1553_validate::{Finding, Severity, ValidationReport};
use serde::{Deserialize, Serialize};

/// Current output schema version.
pub const SCHEMA_VERSION: &str = "1.0";

/// A normalized 1553 event ready for offload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedEvent {
    /// Output schema version (`SCHEMA_VERSION`).
    pub schema_version: String,
    /// Capture source (adapter name).
    pub source: String,
    /// Aircraft / tail identifier (e.g. `"tail-687"`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aircraft_id: Option<String>,
    /// Flight / sortie identifier (e.g. `"2026-12-31T1400Z"`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flight_id: Option<String>,
    /// Bus channel (`"A"`, `"B"`, `"unknown"`).
    pub bus: String,
    /// Capture timestamp in nanoseconds since the capture epoch.
    pub timestamp_ns: u64,
    /// Event discriminator (currently always `"message_observed"`).
    pub event_type: String,
    /// Transfer format (§4.3.3.6).
    pub message_type: String,
    /// Commanding RT address (§4.3.3.5.1.2).
    pub rt_address: u8,
    /// Subaddress, or `None` for a mode command (§4.3.3.5.1.4).
    pub subaddress: Option<u8>,
    /// Transfer direction (`"receive"`/`"transmit"`, §4.3.3.5.1.3).
    pub direction: String,
    /// Data word count, or `None` for a mode command (§4.3.3.5.1.5).
    pub word_count: Option<u8>,
    /// All raw 16-bit words as `0x`-prefixed hex, preserved verbatim.
    pub raw_words: Vec<String>,
    /// Decoded fields.
    pub decoded: Decoded,
    /// Validation outcome.
    pub validation: ValidationView,
}

/// Decoded message fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decoded {
    /// The (primary) command word.
    pub command: milstd1553_core::CommandWord,
    /// The status word, if present.
    pub status: Option<milstd1553_core::StatusWord>,
    /// Data word payloads (16-bit values).
    pub data: Vec<u16>,
}

/// Serializable validation summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationView {
    /// `true` when there are no error-severity findings.
    pub valid: bool,
    /// Warning findings.
    pub warnings: Vec<FindingView>,
    /// Error findings.
    pub errors: Vec<FindingView>,
}

/// A single finding rendered with its standard traceability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingView {
    /// Machine-readable rule name.
    pub rule: String,
    /// MIL-STD-1553C paragraph the rule enforces.
    pub paragraph: String,
    /// Short human-readable summary.
    pub summary: String,
    /// Optional numeric detail.
    pub detail: Option<i64>,
}

/// Parse a `0x`-prefixed (or bare) hex word, saturating to 16 bits. Malformed
/// strings parse as zero rather than panicking, so a sink never drops an
/// event (raw words are still recorded for everything that parses).
fn parse_hex_word(word: &str) -> u16 {
    let trimmed = word.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u16::from_str_radix(hex, 16).unwrap_or(0)
}

impl FindingView {
    fn from_finding(f: &Finding) -> Self {
        Self {
            rule: format!("{:?}", f.rule),
            paragraph: f.rule.paragraph().to_string(),
            summary: f.rule.summary().to_string(),
            detail: f.detail,
        }
    }
}

impl ValidationView {
    /// Build a view from a [`ValidationReport`].
    #[must_use]
    pub fn from_report(report: &ValidationReport) -> Self {
        Self {
            valid: report.is_valid(),
            warnings: report
                .warnings
                .iter()
                .filter(|f| f.severity == Severity::Warning)
                .map(FindingView::from_finding)
                .collect(),
            errors: report
                .errors
                .iter()
                .map(FindingView::from_finding)
                .collect(),
        }
    }
}

fn bus_str(bus: milstd1553_core::BusId) -> &'static str {
    match bus {
        milstd1553_core::BusId::A => "A",
        milstd1553_core::BusId::B => "B",
        milstd1553_core::BusId::Unknown => "unknown",
    }
}

fn message_type_str(mt: MessageType) -> &'static str {
    match mt {
        MessageType::BcToRt => "bc_to_rt",
        MessageType::RtToBc => "rt_to_bc",
        MessageType::RtToRt => "rt_to_rt",
        MessageType::ModeWithoutData => "mode_without_data",
        MessageType::ModeWithDataTransmit => "mode_with_data_transmit",
        MessageType::ModeWithDataReceive => "mode_with_data_receive",
        MessageType::BroadcastBcToRt => "broadcast_bc_to_rt",
        MessageType::BroadcastRtToRt => "broadcast_rt_to_rt",
        MessageType::BroadcastModeWithoutData => "broadcast_mode_without_data",
        MessageType::BroadcastModeWithData => "broadcast_mode_with_data",
        _ => "unknown",
    }
}

/// Render the message's words in wire (transmission) order, which differs by
/// transfer format (§4.3.3.6). Raw words are preserved verbatim, so the order
/// must match what was on the bus.
fn raw_words_of(msg: &Message) -> Vec<String> {
    let cmd = |w: &milstd1553_core::CommandWord| format!("0x{:04X}", encode_command(w));
    let sts = |w: &milstd1553_core::StatusWord| format!("0x{:04X}", encode_status(w));
    let data_words = |words: &mut Vec<String>| {
        for d in &msg.data {
            words.push(format!("0x{:04X}", encode_data(*d)));
        }
    };

    let mut words = vec![cmd(&msg.command)];
    match msg.message_type {
        // command, data(1..N), status  (§4.3.3.6.1 / §4.3.3.6.6)
        MessageType::BcToRt | MessageType::ModeWithDataReceive => {
            data_words(&mut words);
            if let Some(s) = &msg.status {
                words.push(sts(s));
            }
        }
        // command, status, data(1..N)  (§4.3.3.6.2 / §4.3.3.6.4 / §4.3.3.6.5)
        MessageType::RtToBc | MessageType::ModeWithoutData | MessageType::ModeWithDataTransmit => {
            if let Some(s) = &msg.status {
                words.push(sts(s));
            }
            data_words(&mut words);
        }
        // Broadcast transfers suppress the status word (§4.3.3.6.7.1):
        // command, data(1..N).
        MessageType::BroadcastBcToRt | MessageType::BroadcastModeWithData => {
            data_words(&mut words);
        }
        MessageType::BroadcastModeWithoutData => {}
        // RT-to-RT (§4.3.3.6.3): command(recv), command(xmit), status(xmit),
        // data(1..N), status(recv) — the receive status is suppressed for the
        // broadcast variant. Also the deterministic fallback for any future
        // format: emit every word we hold, in wire order.
        _ => {
            if let Some(c2) = &msg.command2 {
                words.push(cmd(c2));
            }
            if let Some(s) = &msg.status {
                words.push(sts(s));
            }
            data_words(&mut words);
            if let Some(s2) = &msg.status2 {
                words.push(sts(s2));
            }
        }
    }
    words
}

impl NormalizedEvent {
    /// Build a normalized event from a reconstructed message and its
    /// validation report.
    #[must_use]
    pub fn from_message(
        source: &str,
        tmsg: &TimestampedMessage,
        report: &ValidationReport,
    ) -> Self {
        let msg = &tmsg.message;
        let cmd = &msg.command;
        let subaddress = if cmd.is_mode_command() {
            None
        } else {
            Some(cmd.subaddress.value())
        };
        Self {
            schema_version: SCHEMA_VERSION.to_string(),
            source: source.to_string(),
            aircraft_id: None,
            flight_id: None,
            bus: bus_str(tmsg.bus).to_string(),
            timestamp_ns: tmsg.timestamp.as_nanos(),
            event_type: "message_observed".to_string(),
            message_type: message_type_str(msg.message_type).to_string(),
            rt_address: cmd.rt_address.value(),
            subaddress,
            direction: match cmd.tr {
                milstd1553_core::TransmitReceive::Receive => "receive",
                milstd1553_core::TransmitReceive::Transmit => "transmit",
            }
            .to_string(),
            word_count: cmd.word_count().map(milstd1553_core::WordCount::get),
            raw_words: raw_words_of(msg),
            decoded: Decoded {
                command: *cmd,
                status: msg.status,
                data: msg.data.iter().map(|d| d.value()).collect(),
            },
            validation: ValidationView::from_report(report),
        }
    }

    /// The raw 16-bit bus words, parsed from their `0x`-prefixed hex form
    /// (malformed entries yield zero).
    pub fn raw_word_values(&self) -> impl Iterator<Item = u16> + '_ {
        self.raw_words.iter().map(|w| parse_hex_word(w))
    }

    /// Stamp the aircraft and flight identifiers that are `Some`.
    #[must_use]
    pub fn with_tags(mut self, aircraft_id: Option<&str>, flight_id: Option<&str>) -> Self {
        if let Some(aircraft) = aircraft_id {
            self.aircraft_id = Some(aircraft.to_string());
        }
        if let Some(flight) = flight_id {
            self.flight_id = Some(flight.to_string());
        }
        self
    }

    /// Tag the event with an aircraft / tail identifier.
    #[must_use]
    pub fn with_aircraft_id(mut self, aircraft_id: impl Into<String>) -> Self {
        self.aircraft_id = Some(aircraft_id.into());
        self
    }

    /// Tag the event with a flight / sortie identifier.
    #[must_use]
    pub fn with_flight_id(mut self, flight_id: impl Into<String>) -> Self {
        self.flight_id = Some(flight_id.into());
        self
    }

    /// Serialize to a single JSON line (no trailing newline).
    ///
    /// # Errors
    /// Returns a [`serde_json::Error`] if serialization fails (it should not
    /// for this always-serializable type).
    pub fn to_json_line(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_hex_word;

    #[test]
    fn parse_hex_word_is_lenient() {
        assert_eq!(parse_hex_word("0xABCD"), 0xABCD);
        assert_eq!(parse_hex_word("1234"), 0x1234);
        assert_eq!(parse_hex_word("not-hex"), 0);
    }
}
