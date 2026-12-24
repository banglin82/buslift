//! Chapter 10 UDP streaming transport (§10.3.9): UDP transfer headers and
//! datagram reassembly back into Chapter 11 packets.
//!
//! A recorder streams Chapter 11 packets over UDP by prefixing each datagram
//! (or each packet/segment within it) with a *UDP transfer header*. Three
//! header formats are defined (§10.3.9.1.2–.6, Figures 10-2..10-8):
//!
//! - **Format 1** — little-endian; a non-segmented header (one or more whole
//!   Chapter 11 packets follow, Figure 10-2/10-4) or a segmented header (one
//!   packet split across datagrams, Figure 10-3/10-5).
//! - **Format 2** — one transfer header per whole-or-partial packet, allowing a
//!   datagram to pack several units (Figure 10-6/10-7).
//! - **Format 3** — a compact 8-byte header with a source ID and an offset to
//!   the first packet start; the packet stream is packed across datagrams
//!   (Figure 10-8).
//!
//! This module parses/encodes the transfer headers and reassembles datagrams
//! into whole Chapter 11 packets, operating purely on byte buffers so it is
//! testable without a socket. The concrete bit layouts follow the reference
//! `irig106lib` `i106_data_stream.h` structures, which are little-endian; the
//! standard describes Format 2 as network byte order, a known discrepancy noted
//! where it applies.

use crate::bytes::{le_u16, le_u32};
use crate::error::{Irig106Error, Result};
use crate::packet::{HEADER_LEN, SYNC_PATTERN};

/// Transfer format identifier (the low nibble of the first header word,
/// §10.3.9.1.2).
pub mod format {
    /// Format 1 (§10.3.9.1.2).
    pub const FORMAT_1: u8 = 1;
    /// Format 2 (§10.3.9.1.4).
    pub const FORMAT_2: u8 = 2;
    /// Format 3 (§10.3.9.1.5).
    pub const FORMAT_3: u8 = 3;
}

/// A parsed UDP transfer header (§10.3.9.1, Figures 10-2..10-8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum UdpTransferHeader {
    /// Format 1, non-segmented: one or more whole Chapter 11 packets follow
    /// (Figure 10-2).
    Format1Full {
        /// UDP message sequence number (24 bits, §10.3.9.1.2).
        udp_seq: u32,
    },
    /// Format 1, segmented: a single Chapter 11 packet split across datagrams
    /// (Figure 10-3).
    Format1Segmented {
        /// UDP message sequence number (24 bits).
        udp_seq: u32,
        /// Channel ID of the packet being segmented.
        channel_id: u16,
        /// Channel sequence number of the packet being segmented.
        channel_seq: u8,
        /// Byte offset of this segment within the Chapter 11 packet.
        segment_offset: u32,
    },
    /// Format 2 header (Figure 10-6). Sizes/offsets are in 32-bit-word units per
    /// §10.3.9.1.4.
    Format2 {
        /// UDP message sequence number (24 bits).
        udp_seq: u32,
        /// Whether this unit carries a complete (`false`) or partial (`true`)
        /// packet (message-type nibble, §10.3.9.1.4).
        segmented: bool,
        /// Total Chapter 11 packet size, in 32-bit words.
        packet_size_words: u32,
        /// Offset of this segment within the packet, in 32-bit words.
        segment_offset_words: u32,
        /// Channel ID of the embedded packet.
        channel_id: u16,
    },
    /// Format 3 header (Figure 10-8).
    Format3 {
        /// Number of 4-bit nibbles in the source-ID field (0..=4, §10.3.9.1.5).
        src_id_len: u8,
        /// Byte offset to the first Chapter 11 packet start in the datagram, or
        /// a special value 0/1/2 (Table 10-4).
        pkt_start_offset: u16,
        /// Datagram sequence number (width depends on `src_id_len`).
        datagram_seq: u32,
        /// Source identifier (width depends on `src_id_len`).
        src_id: u16,
    },
}

/// Message-type nibble: full packets (Figure 10-2) vs. a segment (Figure 10-3).
const MSG_TYPE_FULL: u8 = 0;
const MSG_TYPE_SEGMENTED: u8 = 1;

/// Format 1 non-segmented header length in bytes (Figure 10-2).
pub const F1_FULL_HEADER_LEN: usize = 4;
/// Format 1 segmented header length in bytes (Figure 10-3).
pub const F1_SEGMENTED_HEADER_LEN: usize = 12;
/// Format 2 header length in bytes (Figure 10-6).
pub const F2_HEADER_LEN: usize = 12;
/// Format 3 header length in bytes (Figure 10-8).
pub const F3_HEADER_LEN: usize = 8;

impl UdpTransferHeader {
    /// Parse a transfer header from the start of `buf`, returning the header and
    /// its length in bytes (the payload begins at that offset).
    ///
    /// Returns [`Irig106Error::Truncated`] if `buf` is too short and
    /// [`Irig106Error::Unsupported`] for an unknown format nibble. Never panics.
    pub fn parse(buf: &[u8]) -> Result<(Self, usize)> {
        let word0 = le_u32(buf, 0, "udp transfer header word 0")?;
        let format = (word0 & 0x0F) as u8;
        match format {
            format::FORMAT_1 => {
                let msg_type = ((word0 >> 4) & 0x0F) as u8;
                let udp_seq = word0 >> 8;
                if msg_type == MSG_TYPE_SEGMENTED {
                    let word1 = le_u32(buf, 4, "udp f1 segmented word 1")?;
                    let segment_offset = le_u32(buf, 8, "udp f1 segment offset")?;
                    Ok((
                        UdpTransferHeader::Format1Segmented {
                            udp_seq,
                            channel_id: (word1 & 0xFFFF) as u16,
                            channel_seq: ((word1 >> 16) & 0xFF) as u8,
                            segment_offset,
                        },
                        F1_SEGMENTED_HEADER_LEN,
                    ))
                } else {
                    Ok((
                        UdpTransferHeader::Format1Full { udp_seq },
                        F1_FULL_HEADER_LEN,
                    ))
                }
            }
            format::FORMAT_2 => {
                let msg_type = ((word0 >> 4) & 0x0F) as u8;
                let udp_seq = word0 >> 8;
                let word1 = le_u32(buf, 4, "udp f2 word 1")?;
                let word2 = le_u32(buf, 8, "udp f2 word 2")?;
                // word1: packet_size (24, low) | segment_offset_low8 (high 8).
                // word2: channel_id (16, low) | segment_offset_high16 (high 16).
                let packet_size_words = word1 & 0x00FF_FFFF;
                let segment_offset_low = (word1 >> 24) & 0xFF;
                let channel_id = (word2 & 0xFFFF) as u16;
                let segment_offset_high = (word2 >> 16) & 0xFFFF;
                let segment_offset_words = segment_offset_low | (segment_offset_high << 8);
                Ok((
                    UdpTransferHeader::Format2 {
                        udp_seq,
                        segmented: msg_type == MSG_TYPE_SEGMENTED,
                        packet_size_words,
                        segment_offset_words,
                        channel_id,
                    },
                    F2_HEADER_LEN,
                ))
            }
            format::FORMAT_3 => {
                let src_id_len = ((word0 >> 4) & 0x0F) as u8;
                let pkt_start_offset = ((word0 >> 16) & 0xFFFF) as u16;
                let word1 = le_u32(buf, 4, "udp f3 word 1")?;
                let seq_bits = f3_seq_bits(src_id_len);
                let (datagram_seq, src_id) = if seq_bits == u32::BITS {
                    (word1, 0)
                } else {
                    (
                        word1 & ((1u32 << seq_bits) - 1),
                        u16::try_from(word1 >> seq_bits).unwrap_or(u16::MAX),
                    )
                };
                Ok((
                    UdpTransferHeader::Format3 {
                        src_id_len,
                        pkt_start_offset,
                        datagram_seq,
                        src_id,
                    },
                    F3_HEADER_LEN,
                ))
            }
            other => Err(Irig106Error::Unsupported {
                feature: "udp transfer header format",
                value: u64::from(other),
            }),
        }
    }

    /// The header length in bytes for this variant.
    #[must_use]
    pub const fn header_len(&self) -> usize {
        match self {
            UdpTransferHeader::Format1Full { .. } => F1_FULL_HEADER_LEN,
            UdpTransferHeader::Format1Segmented { .. } => F1_SEGMENTED_HEADER_LEN,
            UdpTransferHeader::Format2 { .. } => F2_HEADER_LEN,
            UdpTransferHeader::Format3 { .. } => F3_HEADER_LEN,
        }
    }

    /// Serialize the header to its on-wire bytes, the inverse of
    /// [`UdpTransferHeader::parse`].
    pub fn encode(&self, out: &mut Vec<u8>) {
        match *self {
            UdpTransferHeader::Format1Full { udp_seq } => {
                let word0 = u32::from(format::FORMAT_1)
                    | (u32::from(MSG_TYPE_FULL) << 4)
                    | ((udp_seq & 0x00FF_FFFF) << 8);
                out.extend_from_slice(&word0.to_le_bytes());
            }
            UdpTransferHeader::Format1Segmented {
                udp_seq,
                channel_id,
                channel_seq,
                segment_offset,
            } => {
                let word0 = u32::from(format::FORMAT_1)
                    | (u32::from(MSG_TYPE_SEGMENTED) << 4)
                    | ((udp_seq & 0x00FF_FFFF) << 8);
                let word1 = u32::from(channel_id) | (u32::from(channel_seq) << 16);
                out.extend_from_slice(&word0.to_le_bytes());
                out.extend_from_slice(&word1.to_le_bytes());
                out.extend_from_slice(&segment_offset.to_le_bytes());
            }
            UdpTransferHeader::Format2 {
                udp_seq,
                segmented,
                packet_size_words,
                segment_offset_words,
                channel_id,
            } => {
                let msg_type = if segmented {
                    MSG_TYPE_SEGMENTED
                } else {
                    MSG_TYPE_FULL
                };
                let word0 = u32::from(format::FORMAT_2)
                    | (u32::from(msg_type) << 4)
                    | ((udp_seq & 0x00FF_FFFF) << 8);
                let seg_low = segment_offset_words & 0xFF;
                let seg_high = (segment_offset_words >> 8) & 0xFFFF;
                let word1 = (packet_size_words & 0x00FF_FFFF) | (seg_low << 24);
                let word2 = u32::from(channel_id) | (seg_high << 16);
                out.extend_from_slice(&word0.to_le_bytes());
                out.extend_from_slice(&word1.to_le_bytes());
                out.extend_from_slice(&word2.to_le_bytes());
            }
            UdpTransferHeader::Format3 {
                src_id_len,
                pkt_start_offset,
                datagram_seq,
                src_id,
            } => {
                let word0 = u32::from(format::FORMAT_3)
                    | (u32::from(src_id_len & 0x0F) << 4)
                    | (u32::from(pkt_start_offset) << 16);
                let seq_bits = f3_seq_bits(src_id_len);
                let word1 = if seq_bits == u32::BITS {
                    datagram_seq
                } else {
                    (datagram_seq & ((1u32 << seq_bits) - 1)) | (u32::from(src_id) << seq_bits)
                };
                out.extend_from_slice(&word0.to_le_bytes());
                out.extend_from_slice(&word1.to_le_bytes());
            }
        }
    }
}

/// Width of the Format 3 datagram sequence number: the source ID takes
/// `src_id_len` nibbles (0..=4) from the top of the second header word
/// (§10.3.9.1.5).
fn f3_seq_bits(src_id_len: u8) -> u32 {
    u32::BITS - u32::from(src_id_len.min(4)) * 4
}

/// Read the Chapter 11 packet length (§11.2.1.1c) from a buffer that begins
/// with a primary header, after confirming the sync pattern. Returns `None` if
/// the prefix is too short or the sync is wrong.
fn packet_length_at_start(buf: &[u8]) -> Option<usize> {
    let sync = le_u16(buf, 0, "sync").ok()?;
    if sync != SYNC_PATTERN {
        return None;
    }
    let len = le_u32(buf, 4, "packet length").ok()?;
    let len = usize::try_from(len).ok()?;
    // A packet is at least a primary header (§11.2.1.1).
    if len < HEADER_LEN {
        return None;
    }
    Some(len)
}

/// Reassembles UDP datagrams (§10.3.9) into whole Chapter 11 packets.
///
/// Push raw datagrams with [`StreamReassembler::push_datagram`]; completed
/// Chapter 11 packets are queued and returned by [`StreamReassembler::next_packet`]
/// (or drained with [`StreamReassembler::drain`]). The reassembler tolerates
/// truncated/garbled datagrams without panicking, skipping what it cannot
/// interpret (the no-discard-of-good-data contract still surfaces every packet
/// it can reconstruct).
#[derive(Debug, Default)]
pub struct StreamReassembler {
    completed: std::collections::VecDeque<Vec<u8>>,
    /// In-progress segmented packets keyed by channel ID (Format 1/2).
    segments: Vec<ChannelSegment>,
    /// Rolling byte stream for Format 3 packed packets.
    stream: Vec<u8>,
    stream_active: bool,
}

#[derive(Debug)]
struct ChannelSegment {
    channel_id: u16,
    channel_seq: Option<u8>,
    buffer: Vec<u8>,
    total: Option<usize>,
}

impl StreamReassembler {
    /// Create an empty reassembler.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of fully reassembled packets waiting to be drained.
    #[must_use]
    pub fn ready_len(&self) -> usize {
        self.completed.len()
    }

    /// Pop the next reassembled Chapter 11 packet, if any.
    pub fn next_packet(&mut self) -> Option<Vec<u8>> {
        self.completed.pop_front()
    }

    /// Drain all currently reassembled packets.
    pub fn drain(&mut self) -> std::collections::vec_deque::Drain<'_, Vec<u8>> {
        self.completed.drain(..)
    }

    /// Parse and reassemble one UDP datagram (§10.3.9). Returns the number of
    /// whole Chapter 11 packets that became available as a result.
    ///
    /// Returns [`Irig106Error::Unsupported`] only if the leading transfer
    /// header has an unknown format nibble; truncated payloads are skipped.
    pub fn push_datagram(&mut self, datagram: &[u8]) -> Result<usize> {
        let before = self.completed.len();
        let (header, header_len) = UdpTransferHeader::parse(datagram)?;
        let payload = datagram.get(header_len..).unwrap_or(&[]);
        match header {
            UdpTransferHeader::Format1Full { .. } => self.ingest_full_packets(payload),
            UdpTransferHeader::Format1Segmented {
                channel_id,
                channel_seq,
                segment_offset,
                ..
            } => self.ingest_segment(
                channel_id,
                Some(channel_seq),
                segment_offset as usize,
                payload,
                None,
            ),
            UdpTransferHeader::Format2 {
                channel_id,
                segmented,
                packet_size_words,
                segment_offset_words,
                ..
            } => {
                if segmented {
                    let total = (packet_size_words as usize) * 4;
                    let offset = (segment_offset_words as usize) * 4;
                    self.ingest_segment(channel_id, None, offset, payload, Some(total));
                } else {
                    self.ingest_full_packets(payload);
                }
            }
            UdpTransferHeader::Format3 {
                pkt_start_offset, ..
            } => self.ingest_stream(pkt_start_offset, payload),
        }
        Ok(self.completed.len() - before)
    }

    /// Format 1/2 "full": the payload is an integral number of whole Chapter 11
    /// packets (§10.3.9.1.3). Split it on packet-length boundaries.
    fn ingest_full_packets(&mut self, mut payload: &[u8]) {
        while let Some(len) = packet_length_at_start(payload) {
            if payload.len() < len {
                break;
            }
            self.completed.push_back(payload[..len].to_vec());
            payload = &payload[len..];
        }
    }

    /// Reassemble one segment of a packet (Format 1 segmented / Format 2).
    /// Segments are expected in increasing offset order (§10.3.9.1.3); a segment
    /// at offset 0 starts a fresh packet.
    fn ingest_segment(
        &mut self,
        channel_id: u16,
        channel_seq: Option<u8>,
        offset: usize,
        payload: &[u8],
        total_hint: Option<usize>,
    ) {
        let slot = if let Some(i) = self
            .segments
            .iter()
            .position(|s| s.channel_id == channel_id)
        {
            i
        } else {
            self.segments.push(ChannelSegment {
                channel_id,
                channel_seq: None,
                buffer: Vec::new(),
                total: None,
            });
            self.segments.len() - 1
        };

        // A fresh start: offset 0, or a new channel sequence number.
        let new_packet =
            offset == 0 || self.segments[slot].channel_seq != channel_seq && channel_seq.is_some();
        if offset == 0 || new_packet {
            self.segments[slot].buffer.clear();
            self.segments[slot].total = total_hint;
            self.segments[slot].channel_seq = channel_seq;
        }

        // Only append contiguous segments; a gap means a lost datagram, so drop
        // the partial packet rather than corrupting it.
        if offset != self.segments[slot].buffer.len() {
            if offset == 0 {
                self.segments[slot].buffer.clear();
            } else {
                self.segments[slot].buffer.clear();
                self.segments[slot].total = None;
                return;
            }
        }
        self.segments[slot].buffer.extend_from_slice(payload);

        // Learn the total length from the primary header once we have it.
        if self.segments[slot].total.is_none()
            && let Some(len) = packet_length_at_start(&self.segments[slot].buffer)
        {
            self.segments[slot].total = Some(len);
        }

        if let Some(total) = self.segments[slot].total
            && self.segments[slot].buffer.len() >= total
        {
            let mut buf = std::mem::take(&mut self.segments[slot].buffer);
            buf.truncate(total);
            self.segments[slot].total = None;
            self.segments[slot].channel_seq = None;
            self.completed.push_back(buf);
        }
    }

    /// Format 3 packed stream (§10.3.9.1.6): append the payload to a rolling
    /// buffer and extract every whole Chapter 11 packet. `pkt_start_offset`
    /// (Table 10-4) realigns the buffer to a packet boundary when starting.
    fn ingest_stream(&mut self, pkt_start_offset: u16, payload: &[u8]) {
        if self.stream_active {
            self.stream.extend_from_slice(payload);
        } else {
            // Not yet locked on: align to the first packet start in this
            // datagram (Table 10-4). Offsets 0 and 2 carry no packet start; 1
            // means the sender doesn't know, so a bridge assumes a start here.
            match pkt_start_offset {
                0 | 2 => return,
                1 => {
                    self.stream_active = true;
                    self.stream.extend_from_slice(payload);
                }
                off => {
                    let start = usize::from(off).saturating_sub(F3_HEADER_LEN);
                    if let Some(slice) = payload.get(start..) {
                        self.stream_active = true;
                        self.stream.extend_from_slice(slice);
                    }
                }
            }
        }
        self.extract_stream_packets();
    }

    fn extract_stream_packets(&mut self) {
        loop {
            // Need at least the sync word to make any decision (§11.2.1.1a).
            if self.stream.len() < 2 {
                break;
            }
            let sync = le_u16(&self.stream, 0, "stream sync").unwrap_or(0);
            if sync == SYNC_PATTERN {
                // Valid sync, but wait until the length field (and then the
                // whole packet) has arrived rather than discarding good bytes.
                if self.stream.len() < 8 {
                    break;
                }
                let Some(len) =
                    packet_length_at_start(&self.stream).filter(|len| len.is_multiple_of(4))
                else {
                    // False sync: step past it so the next one can be found.
                    self.stream.drain(..1);
                    continue;
                };
                if self.stream.len() < len {
                    break;
                }
                let rest = self.stream.split_off(len);
                let packet = std::mem::replace(&mut self.stream, rest);
                self.completed.push_back(packet);
            } else if let Some(pos) = find_next_sync(&self.stream) {
                // Lost sync: scan forward to the next sync pattern.
                self.stream.drain(..pos);
            } else {
                // No sync anywhere; keep only a trailing byte in case the sync
                // pattern straddles the next datagram boundary.
                let keep = self.stream.len().min(1);
                let tail = self.stream.split_off(self.stream.len() - keep);
                self.stream = tail;
                break;
            }
        }
    }
}

/// Find the next Chapter 11 sync pattern (`0xEB25`, §11.2.1.1a) at or after
/// position 1, returning its index, or `None`.
fn find_next_sync(buf: &[u8]) -> Option<usize> {
    let sync = SYNC_PATTERN.to_le_bytes();
    buf.windows(2)
        .enumerate()
        .skip(1)
        .find_map(|(i, w)| (w == sync).then_some(i))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::ChecksumType;
    use crate::writer::PacketWriter;

    fn sample_packet(channel: u16, rtc: u64, body: Vec<u8>) -> Vec<u8> {
        PacketWriter::new(channel, 0x19, rtc, body)
            .with_checksum(ChecksumType::Sixteen)
            .to_vec()
    }

    #[test]
    fn format1_full_header_round_trips() {
        let hdr = UdpTransferHeader::Format1Full { udp_seq: 0x0A_BCDE };
        let mut buf = Vec::new();
        hdr.encode(&mut buf);
        assert_eq!(buf.len(), F1_FULL_HEADER_LEN);
        let (parsed, len) = UdpTransferHeader::parse(&buf).unwrap();
        assert_eq!(parsed, hdr);
        assert_eq!(len, F1_FULL_HEADER_LEN);
    }

    #[test]
    fn format1_segmented_header_round_trips() {
        let hdr = UdpTransferHeader::Format1Segmented {
            udp_seq: 0x12_3456,
            channel_id: 0xABCD,
            channel_seq: 0x7F,
            segment_offset: 0xDEAD_BEEF,
        };
        let mut buf = Vec::new();
        hdr.encode(&mut buf);
        assert_eq!(buf.len(), F1_SEGMENTED_HEADER_LEN);
        assert_eq!(UdpTransferHeader::parse(&buf).unwrap().0, hdr);
    }

    #[test]
    fn format2_header_round_trips() {
        let hdr = UdpTransferHeader::Format2 {
            udp_seq: 0x00_1234,
            segmented: true,
            packet_size_words: 0x00AB_CDEF & 0x00FF_FFFF,
            segment_offset_words: 0x000F_FFFF,
            channel_id: 0x1357,
        };
        let mut buf = Vec::new();
        hdr.encode(&mut buf);
        assert_eq!(buf.len(), F2_HEADER_LEN);
        assert_eq!(UdpTransferHeader::parse(&buf).unwrap().0, hdr);
    }

    #[test]
    fn format3_header_round_trips() {
        let hdr = UdpTransferHeader::Format3 {
            src_id_len: 2,
            pkt_start_offset: 8,
            datagram_seq: 0x00_FEDC,
            src_id: 0x5A,
        };
        let mut buf = Vec::new();
        hdr.encode(&mut buf);
        assert_eq!(buf.len(), F3_HEADER_LEN);
        assert_eq!(UdpTransferHeader::parse(&buf).unwrap().0, hdr);
    }

    #[test]
    fn unknown_format_is_unsupported() {
        let buf = 0u32.to_le_bytes(); // format nibble 0 = reserved
        assert!(matches!(
            UdpTransferHeader::parse(&buf),
            Err(Irig106Error::Unsupported { .. })
        ));
    }

    #[test]
    fn format1_full_datagram_reassembles_multiple_packets() {
        let p1 = sample_packet(0x10, 1, vec![1, 0, 0, 0]);
        let p2 = sample_packet(0x10, 2, vec![2, 0, 0, 0]);
        let mut datagram = Vec::new();
        UdpTransferHeader::Format1Full { udp_seq: 1 }.encode(&mut datagram);
        datagram.extend_from_slice(&p1);
        datagram.extend_from_slice(&p2);

        let mut r = StreamReassembler::new();
        let n = r.push_datagram(&datagram).unwrap();
        assert_eq!(n, 2);
        assert_eq!(r.next_packet().unwrap(), p1);
        assert_eq!(r.next_packet().unwrap(), p2);
        assert!(r.next_packet().is_none());
    }

    #[test]
    fn format1_segmented_reassembles_across_datagrams() {
        let packet = sample_packet(0x20, 7, vec![0xAA; 64]);
        let split = packet.len() / 2;
        let mut r = StreamReassembler::new();

        let mut d1 = Vec::new();
        UdpTransferHeader::Format1Segmented {
            udp_seq: 1,
            channel_id: 0x20,
            channel_seq: 3,
            segment_offset: 0,
        }
        .encode(&mut d1);
        d1.extend_from_slice(&packet[..split]);
        assert_eq!(r.push_datagram(&d1).unwrap(), 0);

        let mut d2 = Vec::new();
        UdpTransferHeader::Format1Segmented {
            udp_seq: 2,
            channel_id: 0x20,
            channel_seq: 3,
            segment_offset: u32::try_from(split).unwrap(),
        }
        .encode(&mut d2);
        d2.extend_from_slice(&packet[split..]);
        assert_eq!(r.push_datagram(&d2).unwrap(), 1);
        assert_eq!(r.next_packet().unwrap(), packet);
    }

    #[test]
    fn format2_segmented_reassembles() {
        let packet = sample_packet(0x30, 9, vec![0x5A; 60]);
        assert_eq!(packet.len() % 4, 0);
        let total_words = u32::try_from(packet.len() / 4).unwrap();
        let split = (packet.len() / 2) & !3; // word-aligned split
        let mut r = StreamReassembler::new();

        let mut d1 = Vec::new();
        UdpTransferHeader::Format2 {
            udp_seq: 1,
            segmented: true,
            packet_size_words: total_words,
            segment_offset_words: 0,
            channel_id: 0x30,
        }
        .encode(&mut d1);
        d1.extend_from_slice(&packet[..split]);
        r.push_datagram(&d1).unwrap();

        let mut d2 = Vec::new();
        UdpTransferHeader::Format2 {
            udp_seq: 2,
            segmented: true,
            packet_size_words: total_words,
            segment_offset_words: u32::try_from(split / 4).unwrap(),
            channel_id: 0x30,
        }
        .encode(&mut d2);
        d2.extend_from_slice(&packet[split..]);
        assert_eq!(r.push_datagram(&d2).unwrap(), 1);
        assert_eq!(r.next_packet().unwrap(), packet);
    }

    #[test]
    fn format3_packed_stream_reassembles() {
        let p1 = sample_packet(0x40, 1, vec![1; 8]);
        let p2 = sample_packet(0x40, 2, vec![2; 8]);
        // Split the concatenated stream across two datagrams mid-packet.
        let mut stream = Vec::new();
        stream.extend_from_slice(&p1);
        stream.extend_from_slice(&p2);
        let cut = p1.len() + 4;

        let mut r = StreamReassembler::new();
        let mut d1 = Vec::new();
        UdpTransferHeader::Format3 {
            src_id_len: 0,
            pkt_start_offset: u16::try_from(F3_HEADER_LEN).unwrap(),
            datagram_seq: 1,
            src_id: 0,
        }
        .encode(&mut d1);
        d1.extend_from_slice(&stream[..cut]);
        r.push_datagram(&d1).unwrap();

        let mut d2 = Vec::new();
        UdpTransferHeader::Format3 {
            src_id_len: 0,
            pkt_start_offset: 0, // no packet starts in this datagram
            datagram_seq: 2,
            src_id: 0,
        }
        .encode(&mut d2);
        d2.extend_from_slice(&stream[cut..]);
        r.push_datagram(&d2).unwrap();

        let packets: Vec<_> = r.drain().collect();
        assert_eq!(packets, vec![p1, p2]);
    }

    #[test]
    fn format3_recovers_from_false_sync_with_bad_length() {
        let packet = sample_packet(0x40, 1, vec![1; 8]);
        for bad_len in [0u32, 8, 30] {
            let mut datagram = Vec::new();
            UdpTransferHeader::Format3 {
                src_id_len: 0,
                pkt_start_offset: 1,
                datagram_seq: 1,
                src_id: 0,
            }
            .encode(&mut datagram);
            datagram.extend_from_slice(&SYNC_PATTERN.to_le_bytes());
            datagram.extend_from_slice(&[0, 0]);
            datagram.extend_from_slice(&bad_len.to_le_bytes());
            datagram.extend_from_slice(&packet);

            let mut r = StreamReassembler::new();
            assert_eq!(r.push_datagram(&datagram).unwrap(), 1, "length {bad_len}");
            assert_eq!(r.next_packet().unwrap(), packet);
        }
    }

    #[test]
    fn format3_source_id_width_follows_src_id_len() {
        for src_id_len in 0..=4u8 {
            let src_bits = u32::from(src_id_len) * 4;
            let hdr = UdpTransferHeader::Format3 {
                src_id_len,
                pkt_start_offset: 8,
                datagram_seq: u32::MAX >> src_bits,
                src_id: u16::try_from((1u32 << src_bits) - 1).unwrap(),
            };
            let mut buf = Vec::new();
            hdr.encode(&mut buf);
            assert_eq!(&buf[4..], &u32::MAX.to_le_bytes());
            assert_eq!(UdpTransferHeader::parse(&buf).unwrap().0, hdr);
        }
    }

    #[test]
    fn truncated_header_is_reported() {
        assert!(matches!(
            UdpTransferHeader::parse(&[0x01, 0x00]),
            Err(Irig106Error::Truncated { .. })
        ));
    }
}
