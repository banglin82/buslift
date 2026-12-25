//! Protocol Buffers wire structs mirroring
//! `docs/schema/normalized-event.proto`. Field numbers and types must stay in
//! step with that file.

use milstd1553_codec::{encode_command, encode_status};
use milstd1553_core::{
    CommandWord, RemoteTerminalAddress, StatusWord, Subaddress, TransmitReceive,
};
use prost::Message;

use crate::record::{Decoded, FindingView, NormalizedEvent, ValidationView};
use crate::sink::SinkError;

#[derive(Clone, PartialEq, Message)]
struct WireEvent {
    #[prost(string, tag = "1")]
    schema_version: String,
    #[prost(string, tag = "2")]
    source: String,
    #[prost(string, tag = "3")]
    bus: String,
    #[prost(uint64, tag = "4")]
    timestamp_ns: u64,
    #[prost(string, tag = "5")]
    event_type: String,
    #[prost(string, tag = "6")]
    message_type: String,
    #[prost(uint32, tag = "7")]
    rt_address: u32,
    #[prost(uint32, optional, tag = "8")]
    subaddress: Option<u32>,
    #[prost(string, tag = "9")]
    direction: String,
    #[prost(uint32, optional, tag = "10")]
    word_count: Option<u32>,
    #[prost(string, repeated, tag = "11")]
    raw_words: Vec<String>,
    #[prost(message, optional, tag = "12")]
    decoded: Option<DecodedFields>,
    #[prost(message, optional, tag = "13")]
    validation: Option<Validation>,
}

#[derive(Clone, PartialEq, Message)]
struct DecodedFields {
    #[prost(message, optional, tag = "1")]
    command: Option<Command>,
    #[prost(message, optional, tag = "2")]
    status: Option<Status>,
    #[prost(uint32, repeated, tag = "3")]
    data: Vec<u32>,
}

#[derive(Clone, PartialEq, Message)]
struct Command {
    #[prost(uint32, tag = "1")]
    raw: u32,
    #[prost(uint32, tag = "2")]
    rt_address: u32,
    #[prost(enumeration = "Direction", tag = "3")]
    tr: i32,
    #[prost(uint32, tag = "4")]
    subaddress: u32,
    #[prost(uint32, tag = "5")]
    count_or_mode: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, prost::Enumeration)]
#[repr(i32)]
enum Direction {
    Unspecified = 0,
    Receive = 1,
    Transmit = 2,
}

#[derive(Clone, PartialEq, Message)]
#[allow(clippy::struct_excessive_bools)]
struct Status {
    #[prost(uint32, tag = "1")]
    raw: u32,
    #[prost(uint32, tag = "2")]
    rt_address: u32,
    #[prost(bool, tag = "3")]
    message_error: bool,
    #[prost(bool, tag = "4")]
    instrumentation: bool,
    #[prost(bool, tag = "5")]
    service_request: bool,
    #[prost(uint32, tag = "6")]
    reserved: u32,
    #[prost(bool, tag = "7")]
    broadcast_command_received: bool,
    #[prost(bool, tag = "8")]
    busy: bool,
    #[prost(bool, tag = "9")]
    subsystem_flag: bool,
    #[prost(bool, tag = "10")]
    dynamic_bus_control_acceptance: bool,
    #[prost(bool, tag = "11")]
    terminal_flag: bool,
}

#[derive(Clone, PartialEq, Message)]
struct Validation {
    #[prost(bool, tag = "1")]
    valid: bool,
    #[prost(message, repeated, tag = "2")]
    warnings: Vec<Finding>,
    #[prost(message, repeated, tag = "3")]
    errors: Vec<Finding>,
}

#[derive(Clone, PartialEq, Message)]
struct Finding {
    #[prost(string, tag = "1")]
    rule: String,
    #[prost(string, tag = "2")]
    paragraph: String,
    #[prost(string, tag = "3")]
    summary: String,
    #[prost(int64, optional, tag = "4")]
    detail: Option<i64>,
}

pub(crate) fn encode(event: &NormalizedEvent) -> Vec<u8> {
    WireEvent::from(event).encode_to_vec()
}

pub(crate) fn decode(bytes: &[u8]) -> Result<NormalizedEvent, SinkError> {
    WireEvent::decode(bytes)
        .map_err(|e| SinkError::Serialize(e.to_string()))?
        .try_into()
}

impl From<&NormalizedEvent> for WireEvent {
    fn from(e: &NormalizedEvent) -> Self {
        Self {
            schema_version: e.schema_version.clone(),
            source: e.source.clone(),
            bus: e.bus.clone(),
            timestamp_ns: e.timestamp_ns,
            event_type: e.event_type.clone(),
            message_type: e.message_type.clone(),
            rt_address: e.rt_address.into(),
            subaddress: e.subaddress.map(Into::into),
            direction: e.direction.clone(),
            word_count: e.word_count.map(Into::into),
            raw_words: e.raw_words.clone(),
            decoded: Some(DecodedFields {
                command: Some((&e.decoded.command).into()),
                status: e.decoded.status.as_ref().map(Into::into),
                data: e.decoded.data.iter().copied().map(Into::into).collect(),
            }),
            validation: Some(Validation {
                valid: e.validation.valid,
                warnings: e.validation.warnings.iter().map(Into::into).collect(),
                errors: e.validation.errors.iter().map(Into::into).collect(),
            }),
        }
    }
}

impl From<&CommandWord> for Command {
    fn from(c: &CommandWord) -> Self {
        let tr = match c.tr {
            TransmitReceive::Receive => Direction::Receive,
            TransmitReceive::Transmit => Direction::Transmit,
        };
        Self {
            raw: encode_command(c).into(),
            rt_address: c.rt_address.value().into(),
            tr: tr.into(),
            subaddress: c.subaddress.value().into(),
            count_or_mode: c.count_or_mode_field().into(),
        }
    }
}

impl From<&StatusWord> for Status {
    fn from(s: &StatusWord) -> Self {
        Self {
            raw: encode_status(s).into(),
            rt_address: s.rt_address.value().into(),
            message_error: s.message_error,
            instrumentation: s.instrumentation,
            service_request: s.service_request,
            reserved: s.reserved.into(),
            broadcast_command_received: s.broadcast_command_received,
            busy: s.busy,
            subsystem_flag: s.subsystem_flag,
            dynamic_bus_control_acceptance: s.dynamic_bus_control_acceptance,
            terminal_flag: s.terminal_flag,
        }
    }
}

impl From<&FindingView> for Finding {
    fn from(f: &FindingView) -> Self {
        Self {
            rule: f.rule.clone(),
            paragraph: f.paragraph.clone(),
            summary: f.summary.clone(),
            detail: f.detail,
        }
    }
}

impl From<Finding> for FindingView {
    fn from(f: Finding) -> Self {
        Self {
            rule: f.rule,
            paragraph: f.paragraph,
            summary: f.summary,
            detail: f.detail,
        }
    }
}

fn invalid(field: &str) -> SinkError {
    SinkError::Serialize(format!(
        "protobuf field `{field}` is missing or out of range"
    ))
}

fn narrow<T: TryFrom<u32>>(value: u32, field: &str) -> Result<T, SinkError> {
    T::try_from(value).map_err(|_| invalid(field))
}

fn address(value: u32) -> Result<RemoteTerminalAddress, SinkError> {
    RemoteTerminalAddress::new(narrow(value, "rt_address")?).map_err(|_| invalid("rt_address"))
}

impl TryFrom<Command> for CommandWord {
    type Error = SinkError;

    fn try_from(c: Command) -> Result<Self, SinkError> {
        let tr = match Direction::try_from(c.tr) {
            Ok(Direction::Receive) => TransmitReceive::Receive,
            Ok(Direction::Transmit) => TransmitReceive::Transmit,
            _ => return Err(invalid("tr")),
        };
        let subaddress = Subaddress::new(narrow(c.subaddress, "subaddress")?)
            .map_err(|_| invalid("subaddress"))?;
        CommandWord::new(
            address(c.rt_address)?,
            tr,
            subaddress,
            narrow(c.count_or_mode, "count_or_mode")?,
        )
        .map_err(|_| invalid("count_or_mode"))
    }
}

impl TryFrom<Status> for StatusWord {
    type Error = SinkError;

    fn try_from(s: Status) -> Result<Self, SinkError> {
        Ok(Self {
            rt_address: address(s.rt_address)?,
            message_error: s.message_error,
            instrumentation: s.instrumentation,
            service_request: s.service_request,
            reserved: narrow(s.reserved, "reserved")?,
            broadcast_command_received: s.broadcast_command_received,
            busy: s.busy,
            subsystem_flag: s.subsystem_flag,
            dynamic_bus_control_acceptance: s.dynamic_bus_control_acceptance,
            terminal_flag: s.terminal_flag,
        })
    }
}

impl TryFrom<WireEvent> for NormalizedEvent {
    type Error = SinkError;

    fn try_from(e: WireEvent) -> Result<Self, SinkError> {
        let decoded = e.decoded.ok_or_else(|| invalid("decoded"))?;
        let validation = e.validation.ok_or_else(|| invalid("validation"))?;
        Ok(Self {
            schema_version: e.schema_version,
            source: e.source,
            bus: e.bus,
            timestamp_ns: e.timestamp_ns,
            event_type: e.event_type,
            message_type: e.message_type,
            rt_address: narrow(e.rt_address, "rt_address")?,
            subaddress: e.subaddress.map(|v| narrow(v, "subaddress")).transpose()?,
            direction: e.direction,
            word_count: e.word_count.map(|v| narrow(v, "word_count")).transpose()?,
            raw_words: e.raw_words,
            decoded: Decoded {
                command: decoded
                    .command
                    .ok_or_else(|| invalid("command"))?
                    .try_into()?,
                status: decoded.status.map(TryInto::try_into).transpose()?,
                data: decoded
                    .data
                    .into_iter()
                    .map(|v| narrow(v, "data"))
                    .collect::<Result<_, _>>()?,
            },
            validation: ValidationView {
                valid: validation.valid,
                warnings: validation.warnings.into_iter().map(Into::into).collect(),
                errors: validation.errors.into_iter().map(Into::into).collect(),
            },
        })
    }
}
