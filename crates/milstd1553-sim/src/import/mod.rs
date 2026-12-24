//! Importers that turn **public MIL-STD-1553 test datasets** into the
//! workspace's canonical [`TimestampedMessage`] model.
//!
//! ## Message-level fixtures, not encoding compliance
//! The public CSV datasets supported here ([`isot`], [`bgu`]) are *simulator
//! or test-bench output already at the message level*: each row is one
//! reconstructed transaction (command/status/data fields), not a raw bit
//! capture. Importing them therefore exercises the **normalize → validate →
//! offload** path with realistic traffic, but it is **not** evidence that the
//! low-level word/parity encoding (§4.3.3.4–§4.3.3.5) is correct. That
//! lower-level compliance is asserted separately by the standards-derived
//! golden vectors in [`crate::golden`].
//!
//! The IRIG 106 Chapter 10 importer ([`ch10`]) is different: it parses
//! on-the-wire 16-bit words out of a recording packet, so it *does* round-trip
//! through the codec.
//!
//! All importers are fallible and never panic on malformed input; range
//! violations surface as [`ImportError`].

pub mod bgu;
pub mod ch10;
pub mod isot;

pub(crate) mod csv;

use milstd1553_core::{
    BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord,
    Subaddress, Timestamp, TimestampedMessage, TransmitReceive, WordCount,
};

/// Errors produced while importing a public dataset.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ImportError {
    /// A required column was absent from the CSV header.
    #[error("missing required column `{0}`")]
    MissingColumn(&'static str),

    /// A field could not be parsed into the expected type.
    #[error("row {row}: cannot parse `{column}` value {value:?}")]
    BadField {
        /// 1-based data row number (excluding the header).
        row: usize,
        /// Column name that failed to parse.
        column: &'static str,
        /// The offending raw text.
        value: String,
    },

    /// A row described a transfer that could not be mapped to a message
    /// (e.g. an unknown communication type, or a field out of the standard's
    /// range — §4.3.3.5.1).
    #[error("row {row}: {detail}")]
    BadRecord {
        /// 1-based data row number (excluding the header).
        row: usize,
        /// Human-readable explanation.
        detail: String,
    },

    /// The binary input was shorter than its declared structure required
    /// (IRIG 106 Chapter 10).
    #[error("truncated input: {0}")]
    Truncated(&'static str),
}

/// Dataset ground-truth label preserved alongside an imported message.
///
/// Public IDS datasets tag each message as normal or attacker-injected; that
/// label is retained so downstream consumers can use the data for evaluation
/// without re-deriving it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordLabel {
    /// The dataset marks this message as normal/legitimate traffic.
    Benign,
    /// The dataset marks this message as malicious/injected.
    Malicious,
    /// The dataset provides no label for this message.
    Unknown,
}

/// One imported message plus its dataset label.
#[derive(Debug, Clone)]
pub struct ImportedMessage {
    /// The reconstructed, timestamped message.
    pub message: TimestampedMessage,
    /// Dataset-provided ground-truth label, if any.
    pub label: RecordLabel,
}

/// The communication type of a dataset row, normalized from the various
/// spellings used by public datasets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnType {
    /// Bus controller to RT (§4.3.3.6.1).
    BcToRt,
    /// RT to bus controller (§4.3.3.6.2).
    RtToBc,
    /// RT to RT (§4.3.3.6.3).
    RtToRt,
    /// A mode command (§4.3.3.6.4–.6); data presence derives from the code.
    Mode,
}

impl ConnType {
    /// Parse a free-text communication-type token (case-insensitive),
    /// tolerating the spellings seen across public datasets.
    pub(crate) fn parse(token: &str) -> Option<Self> {
        let t: String = token
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        match t.as_str() {
            "bcrt" | "bc2rt" | "bctort" | "rtrecv" | "receive" | "rx" => Some(Self::BcToRt),
            "rtbc" | "rt2bc" | "rttobc" | "rtxmit" | "transmit" | "tx" => Some(Self::RtToBc),
            "rtrt" | "rt2rt" | "rttort" => Some(Self::RtToRt),
            "mode" | "modecode" | "modecmd" => Some(Self::Mode),
            _ => None,
        }
    }
}

/// Intermediate, dataset-neutral view of a single message row. CSV importers
/// fill this in from their own column names; [`build_message`] turns it into a
/// canonical [`TimestampedMessage`].
#[derive(Debug)]
pub(crate) struct RawFields {
    pub timestamp_ns: u64,
    pub bus: BusId,
    pub conn_type: Option<ConnType>,
    pub is_mode: bool,
    pub mode_code_value: Option<u8>,
    /// Sending RT address.
    pub sa: Option<u8>,
    /// Sending subaddress.
    pub ssa: Option<u8>,
    /// Receiving RT address.
    pub da: Option<u8>,
    /// Receiving subaddress.
    pub dsa: Option<u8>,
    /// Decoded data-word count (1..=32), if the dataset states it.
    pub word_count: Option<u8>,
    /// Transmit-side status word value (16-bit), if present.
    pub tx_status: Option<u16>,
    /// Receive-side status word value (16-bit), if present.
    pub rx_status: Option<u16>,
    /// Data word values, in order.
    pub data: Vec<u16>,
    /// Ground-truth label.
    pub label: RecordLabel,
}

impl Default for RawFields {
    fn default() -> Self {
        Self {
            timestamp_ns: 0,
            bus: BusId::Unknown,
            conn_type: None,
            is_mode: false,
            mode_code_value: None,
            sa: None,
            ssa: None,
            da: None,
            dsa: None,
            word_count: None,
            tx_status: None,
            rx_status: None,
            data: Vec::new(),
            label: RecordLabel::Unknown,
        }
    }
}

/// Map a dataset channel token to a bus id (`A`/`B`, else `Unknown`).
pub(crate) fn bus_from_channel(token: &str) -> BusId {
    match token.trim().to_ascii_uppercase().as_str() {
        "A" | "0" | "BUS_A" | "BUSA" => BusId::A,
        "B" | "1" | "BUS_B" | "BUSB" => BusId::B,
        _ => BusId::Unknown,
    }
}

/// Convert a timestamp in seconds to whole nanoseconds, saturating at 0 and
/// `u64::MAX` and treating non-finite values as 0.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
pub(crate) fn seconds_to_nanos(seconds: f64) -> u64 {
    let ns = (seconds * 1e9).round();
    if !ns.is_finite() || ns <= 0.0 {
        0
    } else if ns >= u64::MAX as f64 {
        u64::MAX
    } else {
        // Bounds checked above; truncation/sign loss cannot occur here.
        ns as u64
    }
}

fn rt(addr: u8, row: usize) -> Result<RemoteTerminalAddress, ImportError> {
    RemoteTerminalAddress::new(addr).map_err(|_| ImportError::BadRecord {
        row,
        detail: format!("RT address {addr} out of range (0..=31)"),
    })
}

fn subaddr(addr: u8, row: usize) -> Result<Subaddress, ImportError> {
    Subaddress::new(addr).map_err(|_| ImportError::BadRecord {
        row,
        detail: format!("subaddress {addr} out of range (0..=31)"),
    })
}

/// Resolve the raw 5-bit count/mode field from a decoded count or, failing
/// that, the number of data words present (§4.3.3.5.1.5: 0 encodes 32).
fn count_code(fields: &RawFields, row: usize) -> Result<u8, ImportError> {
    let count = match fields.word_count {
        Some(c) => c,
        None => u8::try_from(fields.data.len()).map_err(|_| ImportError::BadRecord {
            row,
            detail: format!(
                "{} data words exceeds the 32-word maximum",
                fields.data.len()
            ),
        })?,
    };
    let wc = WordCount::new(count).map_err(|_| ImportError::BadRecord {
        row,
        detail: format!("word count {count} out of range (1..=32)"),
    })?;
    Ok(wc.to_code())
}

fn data_words(fields: &RawFields) -> Vec<DataWord> {
    fields.data.iter().copied().map(DataWord::new).collect()
}

fn status_or_nominal(value: Option<u16>, responder: RemoteTerminalAddress) -> StatusWord {
    match value {
        // `decode_status` only fails on an out-of-range RT field, which cannot
        // happen for a 5-bit slice; fall back to a nominal word regardless so
        // this stays panic-free.
        Some(v) => {
            milstd1553_codec::decode_status(v).unwrap_or_else(|_| StatusWord::nominal(responder))
        }
        None => StatusWord::nominal(responder),
    }
}

/// Build a canonical [`ImportedMessage`] from dataset-neutral fields.
///
/// The mapping follows the transfer formats of §4.3.3.6. Where a dataset omits
/// the responding RT's status word, a nominal status (§4.3.3.5.3, all flags
/// clear) is synthesized so the reconstructed message is well-formed; this is
/// a fixture convenience, documented in `testdata/README.md`.
pub(crate) fn build_message(
    fields: &RawFields,
    row: usize,
) -> Result<ImportedMessage, ImportError> {
    let message = if fields.is_mode || fields.conn_type == Some(ConnType::Mode) {
        build_mode_message(fields, row)?
    } else {
        match fields.conn_type {
            Some(ConnType::BcToRt) => build_bc_to_rt(fields, row)?,
            Some(ConnType::RtToBc) => build_rt_to_bc(fields, row)?,
            Some(ConnType::RtToRt) => build_rt_to_rt(fields, row)?,
            Some(ConnType::Mode) => unreachable!("handled above"),
            None => {
                return Err(ImportError::BadRecord {
                    row,
                    detail: "unknown or missing communication type".into(),
                });
            }
        }
    };
    Ok(ImportedMessage {
        message: TimestampedMessage {
            message,
            timestamp: Timestamp::from_nanos(fields.timestamp_ns),
            bus: fields.bus,
        },
        label: fields.label,
    })
}

fn build_bc_to_rt(fields: &RawFields, row: usize) -> Result<Message, ImportError> {
    let dest = fields.da.ok_or(ImportError::BadRecord {
        row,
        detail: "BC-to-RT requires a destination RT address".into(),
    })?;
    let rt_addr = rt(dest, row)?;
    let cmd = CommandWord::new(
        rt_addr,
        TransmitReceive::Receive,
        subaddr(fields.dsa.unwrap_or(0), row)?,
        count_code(fields, row)?,
    )
    .map_err(|e| ImportError::BadRecord {
        row,
        detail: e.to_string(),
    })?;
    let msg = if rt_addr.is_broadcast() {
        Message::new(MessageType::BroadcastBcToRt, cmd).with_data(data_words(fields))
    } else {
        Message::new(MessageType::BcToRt, cmd)
            .with_status(status_or_nominal(fields.rx_status, rt_addr))
            .with_data(data_words(fields))
    };
    Ok(msg)
}

fn build_rt_to_bc(fields: &RawFields, row: usize) -> Result<Message, ImportError> {
    let src = fields.sa.ok_or(ImportError::BadRecord {
        row,
        detail: "RT-to-BC requires a source RT address".into(),
    })?;
    let rt_addr = rt(src, row)?;
    let cmd = CommandWord::new(
        rt_addr,
        TransmitReceive::Transmit,
        subaddr(fields.ssa.unwrap_or(0), row)?,
        count_code(fields, row)?,
    )
    .map_err(|e| ImportError::BadRecord {
        row,
        detail: e.to_string(),
    })?;
    Ok(Message::new(MessageType::RtToBc, cmd)
        .with_status(status_or_nominal(fields.tx_status, rt_addr))
        .with_data(data_words(fields)))
}

fn build_rt_to_rt(fields: &RawFields, row: usize) -> Result<Message, ImportError> {
    let dest = fields.da.ok_or(ImportError::BadRecord {
        row,
        detail: "RT-to-RT requires a destination RT address".into(),
    })?;
    let src = fields.sa.ok_or(ImportError::BadRecord {
        row,
        detail: "RT-to-RT requires a source RT address".into(),
    })?;
    let recv_rt = rt(dest, row)?;
    let xmit_rt = rt(src, row)?;
    let code = count_code(fields, row)?;
    let recv_cmd = CommandWord::new(
        recv_rt,
        TransmitReceive::Receive,
        subaddr(fields.dsa.unwrap_or(0), row)?,
        code,
    )
    .map_err(|e| ImportError::BadRecord {
        row,
        detail: e.to_string(),
    })?;
    let xmit_cmd = CommandWord::new(
        xmit_rt,
        TransmitReceive::Transmit,
        subaddr(fields.ssa.unwrap_or(0), row)?,
        code,
    )
    .map_err(|e| ImportError::BadRecord {
        row,
        detail: e.to_string(),
    })?;
    // Wire order is recv-command, xmit-command, xmit-status, data, recv-status
    // (§4.3.3.6.3): `command` holds the receive command, `command2` the
    // transmit command; `status` is the transmitting RT, `status2` the
    // receiving RT. A broadcast destination (§4.3.3.6.7.2) suppresses the
    // receiving RT's status word.
    let broadcast = recv_rt.is_broadcast();
    let msg_type = if broadcast {
        MessageType::BroadcastRtToRt
    } else {
        MessageType::RtToRt
    };
    let mut msg = Message::new(msg_type, recv_cmd).with_data(data_words(fields));
    msg.command2 = Some(xmit_cmd);
    msg.status = Some(status_or_nominal(fields.tx_status, xmit_rt));
    if !broadcast {
        msg.status2 = Some(status_or_nominal(fields.rx_status, recv_rt));
    }
    Ok(msg)
}

fn build_mode_message(fields: &RawFields, row: usize) -> Result<Message, ImportError> {
    let code = fields.mode_code_value.ok_or(ImportError::BadRecord {
        row,
        detail: "mode command requires a mode-code value".into(),
    })?;
    let mode = milstd1553_core::ModeCode::new(code).map_err(|_| ImportError::BadRecord {
        row,
        detail: format!("mode code {code} out of range (0..=31)"),
    })?;
    // A mode command addresses a single RT (or the broadcast address). Prefer
    // the explicit destination, then the source.
    let target = fields.da.or(fields.sa).ok_or(ImportError::BadRecord {
        row,
        detail: "mode command requires an RT address".into(),
    })?;
    let rt_addr = rt(target, row)?;
    let tr = mode.expected_tr().unwrap_or(TransmitReceive::Transmit);
    // Mode commands use the mode-indicator subaddress 00000 (§4.3.3.5.1.4).
    let cmd = CommandWord::new(rt_addr, tr, subaddr(0, row)?, code).map_err(|e| {
        ImportError::BadRecord {
            row,
            detail: e.to_string(),
        }
    })?;
    let needs_data = mode.requires_data_word();
    let broadcast = rt_addr.is_broadcast();
    let message_type = match (broadcast, needs_data, tr) {
        (true, true, _) => MessageType::BroadcastModeWithData,
        (true, false, _) => MessageType::BroadcastModeWithoutData,
        (false, true, TransmitReceive::Receive) => MessageType::ModeWithDataReceive,
        (false, true, TransmitReceive::Transmit) => MessageType::ModeWithDataTransmit,
        (false, false, _) => MessageType::ModeWithoutData,
    };
    let mut msg = Message::new(message_type, cmd);
    if needs_data {
        let dw = fields.data.first().copied().unwrap_or(0);
        msg = msg.with_data(vec![DataWord::new(dw)]);
    }
    if !broadcast {
        let status_val = fields.tx_status.or(fields.rx_status);
        msg = msg.with_status(status_or_nominal(status_val, rt_addr));
    }
    Ok(msg)
}
