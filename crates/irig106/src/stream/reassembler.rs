//! Reassembly of UDP datagrams (§10.3.9) into whole Chapter 11 packets.

use super::header::{F3_HEADER_LEN, UdpTransferHeader};
use crate::bytes::{le_u16, le_u32};
use crate::error::Result;
use crate::packet::{HEADER_LEN, SYNC_PATTERN};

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
    /// Returns [`crate::Irig106Error::Unsupported`] only if the leading transfer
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
    use crate::stream::sample_packet;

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
}
