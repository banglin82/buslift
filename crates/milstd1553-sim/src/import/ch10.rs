//! Importer for **IRIG 106 Chapter 10** MIL-STD-1553 data packets
//! (packet data type `0x19`, Format 1).
//!
//! Source/format: <http://irig106.org/wiki/ch10_handbook:mil-std-1553_data>
//!
//! Unlike the CSV importers, a Chapter 10 packet carries the **on-the-wire
//! 16-bit words**, so this importer decodes them through [`milstd1553_codec`]
//! and reconstructs a [`Message`]. It therefore exercises real word-level
//! decoding (though the sample shipped in `testdata/` is self-generated, not a
//! flight recording — see `testdata/README.md`).
//!
//! ## Packet layout
//! ```text
//! Packet header (24 bytes):
//!   sync 0xEB25 | channel id | packet len | data len |
//!   ver | seq | flags | data type (0x19) | RTC (6) | header checksum
//! Body:
//!   CSDW (4 bytes; message count in low 24 bits)
//!   repeated, per message:
//!     intra-packet time stamp (8 bytes)
//!     block status word (2) | gap times word (2) | length (2)
//!     `length` bytes of 1553 words (2 bytes each, first = command word)
//! ```
//! Packet framing and word extraction are delegated to the [`irig106`] crate
//! (`PacketReader` + `parse_body`); this importer only reconstructs a
//! [`Message`] from the extracted words. The block-status word's RT-to-RT bit
//! (bit 11, Figure 11-20) selects RT-to-RT reconstruction; otherwise the
//! command word's own fields classify the transfer (§4.3.3.6). The block-status
//! word also selects the bus, and intra-packet time stamps are read as 100 ns
//! RTC ticks (§11.2.1.1i).

use super::{ImportError, ImportedMessage, RecordLabel};
use irig106::body::data_type::MIL_STD_1553_FORMAT_1;
use irig106::{
    Bus, Irig106Error, PacketBody, PacketReader, RTC_TICK_NANOS, ReaderOptions, parse_body,
};
use milstd1553_codec::{decode_command, decode_data, decode_status};
use milstd1553_core::{
    BusId, Message, MessageType, Timestamp, TimestampedMessage, TransmitReceive,
};

const SYNC: u16 = 0xEB25;
const DATA_TYPE_1553_FMT1: u8 = MIL_STD_1553_FORMAT_1;
const HEADER_LEN: usize = 24;
/// Block-status-word "RT to RT transfer" flag (bit 11, Figure 11-20).
const BSW_RT_TO_RT: u16 = 1 << 11;

/// Parse a single IRIG 106 Chapter 10 1553 Format-1 packet into messages.
///
/// Packet framing and per-message word extraction are delegated to
/// [`irig106`]; header and data checksums are *not* enforced (the importer
/// tolerates the zeroed checksums used by the self-generated fixtures), but the
/// sync pattern and structural lengths are still validated.
///
/// Returns [`ImportError::Truncated`] if the buffer is shorter than its
/// declared structure, and [`ImportError::BadRecord`] if the sync pattern or
/// data type are not a 1553 Format-1 packet, or a word slice cannot be
/// reconstructed.
pub fn parse_ch10_1553_format1(packet: &[u8]) -> Result<Vec<ImportedMessage>, ImportError> {
    // Lenient framing: tolerate the zeroed checksums in the fixtures, and treat
    // a malformed first packet as an error rather than scanning past it.
    let options = ReaderOptions {
        verify_header_checksums: false,
        verify_data_checksum: false,
        recover_on_error: false,
    };
    let pkt = PacketReader::with_options(packet, options)
        .next()
        .ok_or(ImportError::Truncated("packet header"))?
        .map_err(map_err)?;

    if pkt.header().data_type != DATA_TYPE_1553_FMT1 {
        return Err(ImportError::BadRecord {
            row: 0,
            detail: format!(
                "data type {:#04x} is not 1553 Format 1 ({DATA_TYPE_1553_FMT1:#04x})",
                pkt.header().data_type
            ),
        });
    }

    let body = match parse_body(pkt.header(), pkt.body()).map_err(map_err)? {
        PacketBody::Ms1553(body) => body,
        other => {
            return Err(ImportError::BadRecord {
                row: 0,
                detail: format!("expected a MIL-STD-1553 body, got {other:?}"),
            });
        }
    };

    let mut out = Vec::with_capacity(body.messages.len());
    for (idx, msg) in body.messages.iter().enumerate() {
        let row = idx + 1;
        let message = reconstruct_message(&msg.words, msg.block_status.rt_to_rt(), row)?;
        let bus = if msg.block_status.bus() == Bus::B {
            BusId::B
        } else {
            BusId::A
        };
        out.push(ImportedMessage {
            message: TimestampedMessage {
                message,
                timestamp: Timestamp::from_nanos(msg.timestamp.saturating_mul(RTC_TICK_NANOS)),
                bus,
            },
            label: RecordLabel::Unknown,
        });
    }
    Ok(out)
}

/// Adapt an [`Irig106Error`] to the importer's [`ImportError`].
fn map_err(err: Irig106Error) -> ImportError {
    match err {
        Irig106Error::Truncated { context, .. } => ImportError::Truncated(context),
        other => ImportError::BadRecord {
            row: 0,
            detail: other.to_string(),
        },
    }
}

fn bad(row: usize, detail: impl Into<String>) -> ImportError {
    ImportError::BadRecord {
        row,
        detail: detail.into(),
    }
}

/// Reconstruct a [`Message`] from a slice of on-the-wire words, using the
/// transfer formats of §4.3.3.6. `rt_to_rt` comes from the recording's
/// block-status word.
fn reconstruct_message(words: &[u16], rt_to_rt: bool, row: usize) -> Result<Message, ImportError> {
    let &first = words.first().ok_or_else(|| bad(row, "empty message"))?;
    let command = decode_command(first).map_err(|e| bad(row, e.to_string()))?;
    let data_count = command.word_count().map_or(0, |w| usize::from(w.get()));

    if rt_to_rt {
        return reconstruct_rt_to_rt(words, command, data_count, row);
    }
    if command.subaddress.is_mode_indicator() {
        return reconstruct_mode(words, command, row);
    }
    match command.tr {
        // BC-to-RT (§4.3.3.6.1): command, data…, status. Broadcast suppresses
        // status (§4.3.3.6.7.1).
        TransmitReceive::Receive => {
            let broadcast = command.rt_address.is_broadcast();
            let data = decode_data_words(words, 1, data_count, row)?;
            let msg_type = if broadcast {
                MessageType::BroadcastBcToRt
            } else {
                MessageType::BcToRt
            };
            let mut msg = Message::new(msg_type, command).with_data(data);
            if !broadcast {
                msg.status = Some(status_at(words, 1 + data_count, row)?);
            }
            Ok(msg)
        }
        // RT-to-BC (§4.3.3.6.2): command, status, data….
        TransmitReceive::Transmit => {
            let status = status_at(words, 1, row)?;
            let data = decode_data_words(words, 2, data_count, row)?;
            Ok(Message::new(MessageType::RtToBc, command)
                .with_status(status)
                .with_data(data))
        }
    }
}

fn reconstruct_rt_to_rt(
    words: &[u16],
    recv_cmd: milstd1553_core::CommandWord,
    data_count: usize,
    row: usize,
) -> Result<Message, ImportError> {
    // Wire order (§4.3.3.6.3): recv-cmd, xmit-cmd, xmit-status, data…,
    // recv-status (recv-status suppressed for broadcast, §4.3.3.6.7.2).
    let xmit_raw = *words
        .get(1)
        .ok_or_else(|| bad(row, "RT-to-RT missing transmit command"))?;
    let xmit_cmd = decode_command(xmit_raw).map_err(|e| bad(row, e.to_string()))?;
    let xmit_status = status_at(words, 2, row)?;
    let data = decode_data_words(words, 3, data_count, row)?;

    let broadcast = recv_cmd.rt_address.is_broadcast();
    let msg_type = if broadcast {
        MessageType::BroadcastRtToRt
    } else {
        MessageType::RtToRt
    };
    let mut msg = Message::new(msg_type, recv_cmd).with_data(data);
    msg.command2 = Some(xmit_cmd);
    msg.status = Some(xmit_status);
    if !broadcast {
        msg.status2 = Some(status_at(words, 3 + data_count, row)?);
    }
    Ok(msg)
}

fn reconstruct_mode(
    words: &[u16],
    command: milstd1553_core::CommandWord,
    row: usize,
) -> Result<Message, ImportError> {
    let mode = command
        .mode_code()
        .ok_or_else(|| bad(row, "command word is not a mode command"))?;
    let broadcast = command.rt_address.is_broadcast();
    let needs_data = mode.requires_data_word();
    let receive = command.tr == TransmitReceive::Receive;

    let msg_type = match (broadcast, needs_data, receive) {
        (true, true, _) => MessageType::BroadcastModeWithData,
        (true, false, _) => MessageType::BroadcastModeWithoutData,
        (false, true, true) => MessageType::ModeWithDataReceive,
        (false, true, false) => MessageType::ModeWithDataTransmit,
        (false, false, _) => MessageType::ModeWithoutData,
    };
    let mut msg = Message::new(msg_type, command);
    // Mode-with-data-receive is command, data, status; transmit is command,
    // status, data (§4.3.3.6.5/.6). Without data: command, status.
    if needs_data {
        if receive {
            msg =
                msg.with_data(vec![decode_data(*words.get(1).ok_or_else(|| {
                    bad(row, "mode-with-data (receive) missing data word")
                })?)]);
            if !broadcast {
                msg.status = Some(status_at(words, 2, row)?);
            }
        } else {
            if !broadcast {
                msg.status = Some(status_at(words, 1, row)?);
            }
            let data_idx = if broadcast { 1 } else { 2 };
            msg =
                msg.with_data(vec![decode_data(*words.get(data_idx).ok_or_else(
                    || bad(row, "mode-with-data (transmit) missing data word"),
                )?)]);
        }
    } else if !broadcast {
        msg.status = Some(status_at(words, 1, row)?);
    }
    Ok(msg)
}

fn decode_data_words(
    words: &[u16],
    start: usize,
    count: usize,
    row: usize,
) -> Result<Vec<milstd1553_core::DataWord>, ImportError> {
    let slice = words.get(start..start + count).ok_or_else(|| {
        bad(
            row,
            format!("expected {count} data words at offset {start}"),
        )
    })?;
    Ok(slice.iter().copied().map(decode_data).collect())
}

fn status_at(
    words: &[u16],
    idx: usize,
    row: usize,
) -> Result<milstd1553_core::StatusWord, ImportError> {
    let raw_word = *words
        .get(idx)
        .ok_or_else(|| bad(row, format!("missing status word at offset {idx}")))?;
    decode_status(raw_word).map_err(|e| bad(row, e.to_string()))
}

// --- Encoder (used to generate fixtures and round-trip tests) ---------------

/// A message plus the metadata a Chapter 10 packet records for it.
#[derive(Debug, Clone)]
pub struct Ch10Message {
    /// Intra-packet time stamp, nanoseconds (recorded at 100 ns resolution).
    pub timestamp_ns: u64,
    /// On-the-wire words, in transmission order (first is the command word).
    pub words: Vec<u16>,
    /// Whether the recording marks this as an RT-to-RT transfer.
    pub rt_to_rt: bool,
}

/// Encode messages into a single IRIG 106 Chapter 10 1553 Format-1 packet.
///
/// This is a fixture/test generator producing a structurally valid packet
/// (sync, data type `0x19`, CSDW message count, per-message intra-packet
/// headers). The total packet length is padded to a multiple of four with
/// filler bytes (§11.2.1.1c, §11.2.1.4), while the data length records only the
/// meaningful body. The header and data checksum fields are left zero.
#[must_use]
pub fn encode_ch10_1553_format1(channel: u16, messages: &[Ch10Message]) -> Vec<u8> {
    let mut body = Vec::new();
    // CSDW: message count in the low 24 bits.
    let count = u32::try_from(messages.len()).unwrap_or(0) & 0x00FF_FFFF;
    body.extend_from_slice(&count.to_le_bytes());
    for m in messages {
        body.extend_from_slice(&(m.timestamp_ns / RTC_TICK_NANOS).to_le_bytes());
        let bsw: u16 = if m.rt_to_rt { BSW_RT_TO_RT } else { 0 };
        body.extend_from_slice(&bsw.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes()); // gap times word
        let len = u16::try_from(m.words.len() * 2).unwrap_or(0);
        body.extend_from_slice(&len.to_le_bytes());
        for &w in &m.words {
            body.extend_from_slice(&w.to_le_bytes());
        }
    }

    // Pad the packet to a multiple of four (§11.2.1.1c). The filler sits
    // between the data and the (absent) trailer checksum, so the data length
    // still reports only the meaningful body bytes.
    let data_len = u32::try_from(body.len()).unwrap_or(0);
    let filler = (4 - (HEADER_LEN + body.len()) % 4) % 4;
    let packet_len = u32::try_from(HEADER_LEN + body.len() + filler).unwrap_or(0);
    let mut packet = Vec::with_capacity(HEADER_LEN + body.len() + filler);
    packet.extend_from_slice(&SYNC.to_le_bytes()); // 0..2 sync
    packet.extend_from_slice(&channel.to_le_bytes()); // 2..4 channel id
    packet.extend_from_slice(&packet_len.to_le_bytes()); // 4..8 packet length
    packet.extend_from_slice(&data_len.to_le_bytes()); // 8..12 data length
    packet.push(0); // 12 data type version
    packet.push(0); // 13 sequence number
    packet.push(0); // 14 packet flags
    packet.push(DATA_TYPE_1553_FMT1); // 15 data type
    packet.extend_from_slice(&[0u8; 6]); // 16..22 RTC
    packet.extend_from_slice(&0u16.to_le_bytes()); // 22..24 header checksum
    packet.extend_from_slice(&body);
    packet.resize(packet.len() + filler, 0); // filler to 4-byte boundary
    packet
}

#[cfg(test)]
mod tests {
    use super::*;
    use irig106::Ch10Writer;
    use irig106::ms1553::{BlockStatusWord, Ms1553Message};

    #[test]
    fn bus_comes_from_block_status_and_time_from_rtc_ticks() {
        let message = |ipts, bus_b| Ms1553Message {
            ipts,
            block_status: BlockStatusWord::build(bus_b, false, false),
            gap_times: 0,
            words: crate::golden::bc_to_rt().wire,
        };
        let mut writer = Ch10Writer::new();
        // The channel ID does not select the bus.
        writer.push_ms1553_packet(0, 0, &[message(10, true), message(25, false)], None);

        let imported = parse_ch10_1553_format1(writer.as_bytes()).unwrap();
        let got: Vec<_> = imported
            .iter()
            .map(|m| (m.message.bus, m.message.timestamp.as_nanos()))
            .collect();
        assert_eq!(got, [(BusId::B, 1_000), (BusId::A, 2_500)]);
    }
}
