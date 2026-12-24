//! MIL-STD-1553 Format 1 packet-body **framing** (§11.2.4.2, Figures 11-18..
//! 11-21).
//!
//! This is the Chapter 10/11 *framing* layer for a 1553 data packet body: it
//! splits the body into its channel-specific data word (CSDW) and the sequence
//! of intra-packet headers (IPTS + IPDH) and raw 16-bit message words. It does
//! **not** interpret the 1553 protocol — classifying words as command/status/
//! data, or producing typed [`crate::PacketBody::Ms1553`] values, is the job of
//! the body decoder and the `milstd1553-*` crates. Framing only exposes each
//! message's timestamp, block-status/gap words, and verbatim words, which is
//! what the file reader needs to time-tag messages and what the writer needs to
//! emit a spec-compliant recording.

use crate::bytes::{le_u16, le_u32, le_u64};
use crate::csdw::CSDW_LEN;
use crate::error::{Irig106Error, Result};

/// MIL-STD-1553 Data, Format 1 data type (§11.2.1.1h, Table 11-4).
pub const MS1553_FORMAT_1: u8 = 0x19;

/// Length of the intra-packet time stamp preceding each message (§11.2.4.2c1).
pub const IPTS_LEN: usize = 8;

/// Length of the MIL-STD-1553 Format 1 intra-packet data header: block-status,
/// gap-times, and length words (§11.2.4.2c2, Figure 11-19).
pub const IPDH_LEN: usize = 6;

/// Which message bit the intra-packet time stamp tags (CSDW bits 31-30,
/// §11.2.4.2a, Figure 11-18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TimeTagBit {
    /// `00` — last bit of the last word of the message.
    LastBitLastWord,
    /// `01` — first bit of the first word of the message.
    FirstBitFirstWord,
    /// `10` — last bit of the first (command) word of the message.
    LastBitFirstWord,
    /// `11` — reserved.
    Reserved,
}

impl TimeTagBit {
    fn from_bits(bits: u8) -> Self {
        match bits & 0b11 {
            0 => TimeTagBit::LastBitLastWord,
            1 => TimeTagBit::FirstBitFirstWord,
            2 => TimeTagBit::LastBitFirstWord,
            _ => TimeTagBit::Reserved,
        }
    }

    const fn to_bits(self) -> u32 {
        match self {
            TimeTagBit::LastBitLastWord => 0,
            TimeTagBit::FirstBitFirstWord => 1,
            TimeTagBit::LastBitFirstWord => 2,
            TimeTagBit::Reserved => 3,
        }
    }
}

/// The MIL-STD-1553 packet channel-specific data word (§11.2.4.2a,
/// Figure 11-18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ms1553Csdw {
    /// Time Tag Bits (bits 31-30): which message bit the IPTS tags.
    pub time_tag_bit: TimeTagBit,
    /// Message Count (bits 23-0): number of complete messages in the packet.
    pub message_count: u32,
}

impl Ms1553Csdw {
    /// Parse the CSDW from the start of a 1553 packet body.
    pub fn parse(body: &[u8]) -> Result<Self> {
        let raw = le_u32(body, 0, "1553 channel-specific data word")?;
        Ok(Ms1553Csdw {
            time_tag_bit: TimeTagBit::from_bits((raw >> 30) as u8),
            // Message count is the low 24 bits (§11.2.4.2a).
            message_count: raw & 0x00FF_FFFF,
        })
    }

    /// Serialize the CSDW to its little-endian 32-bit form.
    #[must_use]
    pub const fn to_word(self) -> u32 {
        (self.time_tag_bit.to_bits() << 30) | (self.message_count & 0x00FF_FFFF)
    }
}

/// The MIL-STD-1553 Format 1 block status word (§11.2.4.2c2, Figure 11-20).
///
/// Wraps the raw 16-bit word with named bit accessors. Reserved bits are
/// preserved verbatim so the word round-trips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockStatusWord(pub u16);

impl BlockStatusWord {
    /// Bus ID (bit 13): `false` = channel A, `true` = channel B.
    #[must_use]
    pub const fn bus_is_b(self) -> bool {
        self.0 & (1 << 13) != 0
    }

    /// Message Error (bit 12).
    #[must_use]
    pub const fn message_error(self) -> bool {
        self.0 & (1 << 12) != 0
    }

    /// RT-to-RT Transfer (bit 11): message begins with two command words.
    #[must_use]
    pub const fn rt_to_rt(self) -> bool {
        self.0 & (1 << 11) != 0
    }

    /// Format Error (bit 10).
    #[must_use]
    pub const fn format_error(self) -> bool {
        self.0 & (1 << 10) != 0
    }

    /// Response Time Out (bit 9).
    #[must_use]
    pub const fn response_timeout(self) -> bool {
        self.0 & (1 << 9) != 0
    }

    /// Word Count Error (bit 5).
    #[must_use]
    pub const fn word_count_error(self) -> bool {
        self.0 & (1 << 5) != 0
    }

    /// Sync Type Error (bit 4).
    #[must_use]
    pub const fn sync_type_error(self) -> bool {
        self.0 & (1 << 4) != 0
    }

    /// Invalid Word Error (bit 3).
    #[must_use]
    pub const fn invalid_word_error(self) -> bool {
        self.0 & (1 << 3) != 0
    }

    /// `true` when any of the message's error bits are set (§11.2.4.2c2).
    #[must_use]
    pub const fn has_error(self) -> bool {
        self.message_error()
            || self.format_error()
            || self.response_timeout()
            || self.word_count_error()
            || self.sync_type_error()
            || self.invalid_word_error()
    }

    /// Build a block-status word from its semantic parts. Reserved bits are
    /// left zero (§11.2.4.2c2, Figure 11-20).
    #[must_use]
    pub const fn build(bus_is_b: bool, rt_to_rt: bool, message_error: bool) -> Self {
        let mut word = 0u16;
        if bus_is_b {
            word |= 1 << 13;
        }
        if message_error {
            word |= 1 << 12;
        }
        if rt_to_rt {
            word |= 1 << 11;
        }
        BlockStatusWord(word)
    }
}

/// One framed MIL-STD-1553 message extracted from a packet body: its timestamp,
/// intra-packet data header words, and verbatim 16-bit words (§11.2.4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ms1553Message {
    /// Intra-packet time stamp: a 48-bit RTC or absolute time per the packet
    /// flags (§11.2.4.2c1).
    pub ipts: u64,
    /// Block status word (§11.2.4.2c2, Figure 11-20).
    pub block_status: BlockStatusWord,
    /// Gap times word: RT response times in tenths of µs (§11.2.4.2,
    /// Figure 11-21).
    pub gap_times: u16,
    /// The message's verbatim 16-bit words, first word is the command word.
    pub words: Vec<u16>,
}

/// Bounds-safe iterator over the messages of a MIL-STD-1553 Format 1 packet
/// body (§11.2.4.2). Yields [`Irig106Error::Truncated`] and then stops if the
/// body ends mid-message; never panics.
#[derive(Debug)]
pub struct Ms1553Reader<'a> {
    body: &'a [u8],
    offset: usize,
    remaining: u32,
    failed: bool,
}

impl<'a> Ms1553Reader<'a> {
    /// Begin iterating the messages in a 1553 Format 1 packet `body` (the bytes
    /// after the primary/secondary headers, i.e. [`crate::RawPacket::body`]).
    ///
    /// Returns [`Irig106Error::Truncated`] if the leading CSDW is missing.
    pub fn new(body: &'a [u8]) -> Result<Self> {
        let csdw = Ms1553Csdw::parse(body)?;
        Ok(Ms1553Reader {
            body,
            offset: CSDW_LEN,
            remaining: csdw.message_count,
            failed: false,
        })
    }

    /// The channel-specific data word for this packet body.
    ///
    /// Returns [`Irig106Error::Truncated`] if the body is shorter than a CSDW.
    pub fn csdw(&self) -> Result<Ms1553Csdw> {
        Ms1553Csdw::parse(self.body)
    }
}

impl Iterator for Ms1553Reader<'_> {
    type Item = Result<Ms1553Message>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.remaining == 0 {
            return None;
        }
        match read_message(self.body, self.offset) {
            Ok((message, next_offset)) => {
                self.offset = next_offset;
                self.remaining -= 1;
                Some(Ok(message))
            }
            Err(e) => {
                self.failed = true;
                Some(Err(e))
            }
        }
    }
}

/// Read one IPTS + IPDH + words element at `offset`, returning the message and
/// the offset just past it.
fn read_message(body: &[u8], offset: usize) -> Result<(Ms1553Message, usize)> {
    let ipts = le_u64(body, offset, "1553 intra-packet time stamp")?;
    let bsw = le_u16(body, offset + IPTS_LEN, "1553 block status word")?;
    let gap = le_u16(body, offset + IPTS_LEN + 2, "1553 gap times word")?;
    let length = le_u16(body, offset + IPTS_LEN + 4, "1553 message length word")? as usize;
    if !length.is_multiple_of(2) {
        return Err(Irig106Error::BadField {
            field: "1553 message length",
            value: length as u64,
            reason: "message byte length is not word-aligned",
        });
    }
    let words_start = offset + IPTS_LEN + IPDH_LEN;
    let words_end = words_start
        .checked_add(length)
        .ok_or(Irig106Error::Truncated {
            context: "1553 message words",
            needed: length,
            available: 0,
        })?;
    let word_bytes = body
        .get(words_start..words_end)
        .ok_or(Irig106Error::Truncated {
            context: "1553 message words",
            needed: words_end,
            available: body.len(),
        })?;
    let words = word_bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Ok((
        Ms1553Message {
            ipts,
            block_status: BlockStatusWord(bsw),
            gap_times: gap,
            words,
        },
        words_end,
    ))
}

/// Assembles a MIL-STD-1553 Format 1 packet **body** (CSDW + framed messages,
/// §11.2.4.2) for use by the file writer and offload sink. Produces exactly the
/// bytes [`Ms1553Reader`] reads back.
#[derive(Debug, Clone, Default)]
pub struct Ms1553Body {
    time_tag_bit: Option<TimeTagBit>,
    messages: Vec<Ms1553Message>,
}

impl Ms1553Body {
    /// Begin an empty 1553 packet body. The default time-tag-bit is `00` (last
    /// bit of the last word, §11.2.4.2a).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the time-tag-bit field recorded in the CSDW (§11.2.4.2a).
    #[must_use]
    pub fn with_time_tag_bit(mut self, ttb: TimeTagBit) -> Self {
        self.time_tag_bit = Some(ttb);
        self
    }

    /// Append one framed message.
    #[must_use]
    pub fn push(mut self, message: Ms1553Message) -> Self {
        self.messages.push(message);
        self
    }

    /// Number of messages queued.
    #[must_use]
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Whether no messages are queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Serialize the body: a CSDW followed by each message's IPTS, IPDH, and
    /// words (§11.2.4.2).
    #[must_use]
    pub fn to_body(&self) -> Vec<u8> {
        let count = u32::try_from(self.messages.len()).unwrap_or(u32::MAX);
        let csdw = Ms1553Csdw {
            time_tag_bit: self.time_tag_bit.unwrap_or(TimeTagBit::LastBitLastWord),
            message_count: count,
        };
        let mut out = Vec::new();
        out.extend_from_slice(&csdw.to_word().to_le_bytes());
        for msg in &self.messages {
            out.extend_from_slice(&msg.ipts.to_le_bytes());
            out.extend_from_slice(&msg.block_status.0.to_le_bytes());
            out.extend_from_slice(&msg.gap_times.to_le_bytes());
            let length = u16::try_from(msg.words.len() * 2).unwrap_or(u16::MAX);
            out.extend_from_slice(&length.to_le_bytes());
            for &w in &msg.words {
                out.extend_from_slice(&w.to_le_bytes());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_messages() -> Vec<Ms1553Message> {
        vec![
            Ms1553Message {
                ipts: 1_000,
                block_status: BlockStatusWord::build(false, false, false),
                gap_times: 0,
                words: vec![0x1842, 0x1111, 0x2800],
            },
            Ms1553Message {
                ipts: 2_000,
                block_status: BlockStatusWord::build(true, true, false),
                gap_times: 0x0040,
                words: vec![0x0C22, 0x2800, 0x0822, 0x2800, 0xAAAA, 0xBBBB],
            },
        ]
    }

    #[test]
    fn body_round_trips_through_reader() {
        let body = Ms1553Body::new()
            .with_time_tag_bit(TimeTagBit::LastBitFirstWord)
            .push(sample_messages()[0].clone())
            .push(sample_messages()[1].clone())
            .to_body();

        let reader = Ms1553Reader::new(&body).expect("csdw");
        assert_eq!(
            reader.csdw().unwrap().time_tag_bit,
            TimeTagBit::LastBitFirstWord
        );
        let parsed: Vec<_> = Ms1553Reader::new(&body)
            .unwrap()
            .collect::<Result<_>>()
            .expect("all messages parse");
        assert_eq!(parsed, sample_messages());
    }

    #[test]
    fn block_status_bits_match_figure_11_20() {
        let bsw = BlockStatusWord::build(true, true, true);
        assert!(bsw.bus_is_b());
        assert!(bsw.rt_to_rt());
        assert!(bsw.message_error());
        assert!(bsw.has_error());
        assert_eq!(bsw.0 & (1 << 13), 1 << 13);
        assert_eq!(bsw.0 & (1 << 11), 1 << 11);
        assert_eq!(bsw.0 & (1 << 12), 1 << 12);
    }

    #[test]
    fn truncated_message_yields_error_then_stops() {
        let mut body = Ms1553Body::new()
            .push(sample_messages()[0].clone())
            .to_body();
        body.truncate(body.len() - 2); // chop a word
        let results: Vec<_> = Ms1553Reader::new(&body).unwrap().collect();
        assert_eq!(results.len(), 1);
        assert!(results[0].is_err());
    }

    #[test]
    fn odd_length_word_is_rejected() {
        // CSDW with one message, length word = 3 (not word-aligned).
        let mut body = Vec::new();
        body.extend_from_slice(&1u32.to_le_bytes()); // csdw msgcount=1
        body.extend_from_slice(&0u64.to_le_bytes()); // ipts
        body.extend_from_slice(&0u16.to_le_bytes()); // bsw
        body.extend_from_slice(&0u16.to_le_bytes()); // gap
        body.extend_from_slice(&3u16.to_le_bytes()); // length = 3 (odd)
        body.extend_from_slice(&[0, 0, 0]);
        let results: Vec<_> = Ms1553Reader::new(&body).unwrap().collect();
        assert!(matches!(
            results.as_slice(),
            [Err(Irig106Error::BadField { .. })]
        ));
    }

    #[test]
    fn empty_body_has_no_messages() {
        let body = Ms1553Body::new().to_body();
        let parsed: Vec<_> = Ms1553Reader::new(&body).unwrap().collect();
        assert_eq!(parsed.len(), 0);
    }
}
