//! UDP transfer headers (§10.3.9.1): parsing and encoding for Formats 1-3.

use crate::bytes::le_u32;
use crate::error::{Irig106Error, Result};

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

#[cfg(test)]
mod tests {
    use super::*;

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
