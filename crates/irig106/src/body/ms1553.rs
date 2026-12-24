//! MIL-STD-1553 Bus Data Packet, Format 1 body (§11.2.4.2,
//! Figures 11-18/19/20/21).
//!
//! The body begins with a channel-specific data word (CSDW) carrying the
//! message count and time-tag selector, followed by one intra-packet header
//! (IPH) plus raw message words per 1553 transaction. This module decodes the
//! *framing* only: it surfaces the per-message intra-packet time stamp, the
//! typed block-status word (bus, error flags, RT-to-RT), the gap-times word,
//! and the raw on-the-wire 16-bit words (first word is the command word). It
//! deliberately does not reconstruct higher-level transactions — that is the
//! job of `milstd1553-codec`/`milstd1553-bm`, which consume [`Ms1553Message::words`]
//! and treat the block-status error flags as inputs, not gospel.

use crate::bytes::{le_u16, le_u64};
use crate::csdw::Csdw;
use crate::error::{Irig106Error, Result};

/// Length of the MIL-STD-1553 channel-specific data word in bytes (§11.2.4.2a).
pub const CSDW_LEN: usize = 4;
/// Length of the intra-packet time stamp in bytes (§11.2.4.2c(1)).
pub const IPTS_LEN: usize = 8;
/// Fixed length of the intra-packet data header in bytes (§11.2.4.2c(2)).
pub const IPDH_LEN: usize = 6;

/// Which MIL-STD-1553 bus (channel) a message was captured from, from the
/// block-status word Bus ID bit (§11.2.4.2c(2), Figure 11-20).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bus {
    /// Message was captured from channel A (BID = 0).
    A,
    /// Message was captured from channel B (BID = 1).
    B,
}

/// Time Tag Bits (TTB), CSDW bits 31-30: which bit of the 1553 message the
/// intra-packet time stamp tags (§11.2.4.2a).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeTagBits {
    /// `00` — last bit of the last word of the message.
    LastBitOfLastWord,
    /// `01` — first bit of the first word of the message.
    FirstBitOfFirstWord,
    /// `10` — last bit of the first (command) word of the message.
    LastBitOfFirstWord,
    /// `11` — reserved.
    Reserved,
}

/// The MIL-STD-1553 block-status word (§11.2.4.2c(2), Figure 11-20).
///
/// Carries the message bus and any 1553 protocol errors observed during the
/// transfer. Bit positions follow Figure 11-20 exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockStatusWord(pub u16);

impl BlockStatusWord {
    /// Bit 13 — bus the message was captured from (`0` = A, `1` = B).
    #[must_use]
    pub const fn bus(self) -> Bus {
        if self.0 & (1 << 13) != 0 {
            Bus::B
        } else {
            Bus::A
        }
    }

    /// Bit 12 — a message error was encountered.
    #[must_use]
    pub const fn message_error(self) -> bool {
        self.0 & (1 << 12) != 0
    }

    /// Bit 11 — the transfer was an RT-to-RT transfer (begins with two command
    /// words).
    #[must_use]
    pub const fn rt_to_rt(self) -> bool {
        self.0 & (1 << 11) != 0
    }

    /// Bit 10 — a format error (an illegal gap other than a response timeout).
    #[must_use]
    pub const fn format_error(self) -> bool {
        self.0 & (1 << 10) != 0
    }

    /// Bit 9 — a response timeout occurred (no status word within 14 µs).
    #[must_use]
    pub const fn response_timeout(self) -> bool {
        self.0 & (1 << 9) != 0
    }

    /// Bit 5 — a word count error (transmitted word count differs from the
    /// command word).
    #[must_use]
    pub const fn word_count_error(self) -> bool {
        self.0 & (1 << 5) != 0
    }

    /// Bit 4 — a sync type error (incorrect sync type).
    #[must_use]
    pub const fn sync_type_error(self) -> bool {
        self.0 & (1 << 4) != 0
    }

    /// Bit 3 — an invalid word error (Manchester/parity/bit-count error).
    #[must_use]
    pub const fn invalid_word_error(self) -> bool {
        self.0 & (1 << 3) != 0
    }

    /// `true` if any error flag (ME, FE, TM, LE, SE, WE) is set. Per §11.2.4.2d
    /// the first word after the length word is a command word only when no
    /// error occurred.
    #[must_use]
    pub const fn any_error(self) -> bool {
        self.message_error()
            || self.format_error()
            || self.response_timeout()
            || self.word_count_error()
            || self.sync_type_error()
            || self.invalid_word_error()
    }
}

/// The MIL-STD-1553 gap-times word (§11.2.4.2c, Figure 11-21).
///
/// Both gaps are expressed in tenths of a microsecond. `GAP1` (bits 7-0) is the
/// command/data-to-status gap; `GAP2` (bits 15-8) is the data-to-second-status
/// gap, meaningful only for RT-to-RT messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GapTimesWord(pub u16);

impl GapTimesWord {
    /// `GAP1` — bits 7-0 (little-endian low byte), in tenths of a microsecond.
    #[must_use]
    pub const fn gap1_tenths_us(self) -> u8 {
        self.0.to_le_bytes()[0]
    }

    /// `GAP2` — bits 15-8 (little-endian high byte), in tenths of a microsecond
    /// (RT-to-RT only).
    #[must_use]
    pub const fn gap2_tenths_us(self) -> u8 {
        self.0.to_le_bytes()[1]
    }
}

/// One MIL-STD-1553 message recovered from the packet (§11.2.4.2c).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ms1553Message {
    /// Intra-packet time stamp: the 8-byte time tag of the message (§11.2.4.2c(1)).
    /// Interpreted using the packet's time source/format and the CSDW TTB
    /// selector.
    pub timestamp: u64,
    /// The decoded block-status word (§11.2.4.2c(2)).
    pub block_status: BlockStatusWord,
    /// The decoded gap-times word (§11.2.4.2c, Figure 11-21).
    pub gap_times: GapTimesWord,
    /// Message length in bytes as recorded in the length word (§11.2.4.2c).
    pub length_bytes: u16,
    /// Raw on-the-wire 16-bit words of the transaction (command, status, and
    /// data words). The first word is the command word unless an error is
    /// flagged in [`BlockStatusWord`].
    pub words: Vec<u16>,
}

/// A decoded MIL-STD-1553 Format 1 packet body (§11.2.4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ms1553Body {
    /// Time Tag Bits (CSDW bits 31-30): which message bit the IPTS tags.
    pub time_tag_bits: TimeTagBits,
    /// Number of messages declared in the CSDW (bits 23-0).
    pub message_count: u32,
    /// The decoded messages, in packet order.
    pub messages: Vec<Ms1553Message>,
}

impl Ms1553Body {
    /// Parse a MIL-STD-1553 Format 1 body (§11.2.4.2) from the trailer-stripped
    /// packet body bytes (CSDW + per-message IPH + words).
    ///
    /// Bounds-safe: returns [`Irig106Error::Truncated`] if any field runs past
    /// the body, and [`Irig106Error::BadField`] if a message length word is not
    /// word-aligned. Never panics, even on a hostile message count.
    pub fn parse(body: &[u8]) -> Result<Self> {
        let csdw = Csdw::parse(body)?;
        let time_tag_bits = match csdw.field(30, 2) {
            0b00 => TimeTagBits::LastBitOfLastWord,
            0b01 => TimeTagBits::FirstBitOfFirstWord,
            0b10 => TimeTagBits::LastBitOfFirstWord,
            _ => TimeTagBits::Reserved,
        };
        let message_count = csdw.field(0, 24);

        // Do not pre-allocate from the untrusted count; grow as messages parse.
        let mut messages = Vec::new();
        let mut offset = CSDW_LEN;
        for _ in 0..message_count {
            let timestamp = le_u64(body, offset, "1553 intra-packet time stamp")?;
            offset += IPTS_LEN;

            let block_status = BlockStatusWord(le_u16(body, offset, "1553 block status word")?);
            let gap_times = GapTimesWord(le_u16(body, offset + 2, "1553 gap times word")?);
            let length_bytes = le_u16(body, offset + 4, "1553 message length word")?;
            offset += IPDH_LEN;

            if length_bytes % 2 != 0 {
                return Err(Irig106Error::BadField {
                    field: "1553 message length word",
                    value: u64::from(length_bytes),
                    reason: "message byte length is not word-aligned",
                });
            }
            let length = usize::from(length_bytes);
            let word_bytes = body
                .get(offset..offset + length)
                .ok_or(Irig106Error::Truncated {
                    context: "1553 message words",
                    needed: offset + length,
                    available: body.len(),
                })?;
            offset += length;

            let words = word_bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();

            messages.push(Ms1553Message {
                timestamp,
                block_status,
                gap_times,
                length_bytes,
                words,
            });
        }

        Ok(Ms1553Body {
            time_tag_bits,
            message_count,
            messages,
        })
    }
}
