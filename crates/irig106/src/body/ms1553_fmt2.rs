//! MIL-STD-1553 Bus Data Packet, Format 2 (16PP194 weapons bus) body
//! (§11.2.4.3, Figures 11-21/22/23/24/25).
//!
//! Format 2 packets record transactions on the F-16 16PP194 weapons multiplex
//! bus (defined in document 16PP362B). The body begins with a channel-specific
//! data word (CSDW) carrying the transaction count, followed for each
//! transaction by an intra-packet time stamp (IPTS), an intra-packet data
//! header (IPDH = STATUS word + LENGTH word), and the transaction data.
//!
//! A complete transaction is six 32-bit words — `COMMAND (1)`, `COMMAND (1)
//! ECHO`, `COMMAND (2)`, `COMMAND (3) GO/NOGO`, `COMMAND (4) GO/NOGO ECHO`, and
//! `STATUS` — where each 26-bit 16PP194 word is formatted into two 16-bit words
//! (Figure 11-24). This module decodes the *framing* only: it surfaces the
//! per-transaction time stamp, the typed [`Pp194StatusWord`], the length word,
//! and the raw on-the-wire 16-bit words, plus typed [`Pp194Word`] accessors for
//! the bus id / gap / error bits and the RIU-addressed data field. The length
//! word (not a hard-coded `0x18`) bounds the data read so truncated or partial
//! transactions are surfaced rather than rejected.

use crate::bytes::{le_u16, le_u64};
use crate::csdw::Csdw;
use crate::error::{Irig106Error, Result};

/// Length of the 16PP194 channel-specific data word in bytes (§11.2.4.3a).
pub const CSDW_LEN: usize = 4;
/// Length of the intra-packet time stamp in bytes (§11.2.4.3c).
pub const IPTS_LEN: usize = 8;
/// Length of the intra-packet data header in bytes: STATUS + LENGTH
/// (§11.2.4.3c).
pub const IPDH_LEN: usize = 4;
/// Fixed intra-packet data length of a complete transaction in bytes — six
/// 32-bit words (§11.2.4.3c, the LENGTH word is fixed to `0x18`).
pub const TRANSACTION_LEN: usize = 0x18;

/// 16PP194 bus identification (§11.2.4.3e, Figure 11-24), from the 3-bit BUS ID
/// field (bits 15-13) of a recorded 16PP194 word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pp194BusId {
    /// `000` — incomplete transaction.
    IncompleteTransaction,
    /// `001` — response bus B.
    ResponseBusB,
    /// `010` — response bus A.
    ResponseBusA,
    /// `011` — response bus A and B.
    ResponseBusAandB,
    /// `100` — Communication Interface Unit (CIU) right, bus B.
    CiuRightBusB,
    /// `101` — CIU right, bus A.
    CiuRightBusA,
    /// `110` — CIU left, bus B.
    CiuLeftBusB,
    /// `111` — CIU left, bus A.
    CiuLeftBusA,
}

impl Pp194BusId {
    /// Decode the 3-bit BUS ID field. Only the low three bits are used.
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        match bits & 0b111 {
            0b000 => Pp194BusId::IncompleteTransaction,
            0b001 => Pp194BusId::ResponseBusB,
            0b010 => Pp194BusId::ResponseBusA,
            0b011 => Pp194BusId::ResponseBusAandB,
            0b100 => Pp194BusId::CiuRightBusB,
            0b101 => Pp194BusId::CiuRightBusA,
            0b110 => Pp194BusId::CiuLeftBusB,
            _ => Pp194BusId::CiuLeftBusA,
        }
    }
}

/// The 16PP194 intra-packet data header STATUS word (§11.2.4.3c, Figure 11-23).
///
/// Carries error and special-handling information about the transaction. Bit
/// positions follow Figure 11-23 exactly. A set bit (`1`) indicates the
/// condition is present.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pp194StatusWord(pub u16);

impl Pp194StatusWord {
    /// Bit 15 — Transaction Error (TE): an error condition was found in the
    /// transaction.
    #[must_use]
    pub const fn transaction_error(self) -> bool {
        self.0 & (1 << 15) != 0
    }

    /// Bit 14 — Reset (RE): a 16PP194 bus master reset assertion was detected.
    #[must_use]
    pub const fn reset(self) -> bool {
        self.0 & (1 << 14) != 0
    }

    /// Bit 13 — Message Time Out (TM): a transaction time out occurred.
    #[must_use]
    pub const fn message_timeout(self) -> bool {
        self.0 & (1 << 13) != 0
    }

    /// Bit 6 — Status Error (SE): the status word was missing in the
    /// transaction.
    #[must_use]
    pub const fn status_error(self) -> bool {
        self.0 & (1 << 6) != 0
    }

    /// Bit 3 — Echo Error (EE): the echo word was missing in the transaction.
    #[must_use]
    pub const fn echo_error(self) -> bool {
        self.0 & (1 << 3) != 0
    }

    /// `true` if any error/missing-word flag (TE, TM, SE, EE) is set. The reset
    /// flag (RE) is an informational bus event, not a transaction error, so it
    /// is excluded.
    #[must_use]
    pub const fn any_error(self) -> bool {
        self.transaction_error()
            || self.message_timeout()
            || self.status_error()
            || self.echo_error()
    }
}

/// One recorded 26-bit 16PP194 word, formatted into two 16-bit words
/// (§11.2.4.3e, Figures 11-24/11-25).
///
/// The first ("high") 16-bit word carries the metadata (bus id, gap, error
/// bits) and the high byte of the data word; the second ("low") 16-bit word
/// carries data-word bits 16-1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pp194Word {
    /// First 16-bit word (Figure 11-24, bits 31-16): metadata + data bits 24-17.
    pub hi: u16,
    /// Second 16-bit word (Figure 11-24, bits 15-0): data bits 16-1.
    pub lo: u16,
}

impl Pp194Word {
    /// BUS ID (Figure 11-24, bits 15-13 of the high word).
    #[must_use]
    pub const fn bus_id(self) -> Pp194BusId {
        Pp194BusId::from_bits((self.hi >> 13) as u8)
    }

    /// GAP code (Figure 11-24, bits 12-10 of the high word). The 3-bit value
    /// maps to a gap-time range per the Chapter 10 standard.
    #[must_use]
    pub const fn gap_code(self) -> u8 {
        ((self.hi >> 10) & 0b111) as u8
    }

    /// Word Bit Error `W` (Figure 11-24, bit 9): a Manchester error was detected
    /// in the word.
    #[must_use]
    pub const fn manchester_error(self) -> bool {
        self.hi & (1 << 9) != 0
    }

    /// Word Parity Error `P` (Figure 11-24, bit 8): a parity error occurred in
    /// the word.
    #[must_use]
    pub const fn parity_error(self) -> bool {
        self.hi & (1 << 8) != 0
    }

    /// The full 24-bit 16PP194 data word (bits 24-1): the high byte (bits 24-17)
    /// from the high word and the 16-bit data field (bits 16-1) from the low
    /// word.
    #[must_use]
    pub const fn data_word(self) -> u32 {
        ((self.hi as u32 & 0xFF) << 16) | self.lo as u32
    }

    /// RIU address (Figure 11-25): data-word bits 24-21 (high nibble of the high
    /// byte).
    #[must_use]
    pub const fn riu_address(self) -> u8 {
        ((self.hi >> 4) & 0xF) as u8
    }

    /// RIU subaddress (Figure 11-25): data-word bits 20-17 (low nibble of the
    /// high byte).
    #[must_use]
    pub const fn riu_subaddress(self) -> u8 {
        (self.hi & 0xF) as u8
    }

    /// The 16-bit data field (data-word bits 16-1).
    #[must_use]
    pub const fn data(self) -> u16 {
        self.lo
    }
}

/// One 16PP194 transaction recovered from the packet (§11.2.4.3c).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pp194Transaction {
    /// Intra-packet time stamp: the 8-byte time tag of the transaction. The low
    /// 48 bits are a relative time stamp; the high 16 bits are zero
    /// (§11.2.4.3c).
    pub timestamp: u64,
    /// The decoded intra-packet data header STATUS word (§11.2.4.3c).
    pub status: Pp194StatusWord,
    /// Intra-packet data length in bytes from the LENGTH word (`0x18` for a
    /// complete transaction).
    pub length_bytes: u16,
    /// Raw on-the-wire 16-bit words of the transaction, in recorded order (each
    /// 16PP194 word is two consecutive entries: high word then low word).
    pub words: Vec<u16>,
}

impl Pp194Transaction {
    /// The recorded 16PP194 words as typed [`Pp194Word`] pairs. A trailing
    /// unpaired 16-bit word (only possible for a truncated/partial transaction)
    /// is omitted.
    #[must_use]
    pub fn pp194_words(&self) -> Vec<Pp194Word> {
        self.words
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| Pp194Word { hi: c[0], lo: c[1] })
            .collect()
    }
}

/// A decoded MIL-STD-1553 Format 2 (16PP194) packet body (§11.2.4.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ms1553Format2Body {
    /// Number of transactions declared in the CSDW (MSGCOUNT, bits 31-0).
    pub transaction_count: u32,
    /// The decoded transactions, in packet order.
    pub transactions: Vec<Pp194Transaction>,
}

impl Ms1553Format2Body {
    /// Parse a MIL-STD-1553 Format 2 (16PP194) body (§11.2.4.3) from the
    /// trailer-stripped packet body bytes (CSDW + per-transaction IPH + words).
    ///
    /// Bounds-safe: returns [`Irig106Error::Truncated`] if any field runs past
    /// the body, and [`Irig106Error::BadField`] if a length word is not
    /// word-aligned. Never panics, even on a hostile transaction count.
    pub fn parse(body: &[u8]) -> Result<Self> {
        // §11.2.4.3a CSDW: MSGCOUNT occupies all 32 bits (no time-tag field).
        let csdw = Csdw::parse(body)?;
        let transaction_count = csdw.raw();

        // Do not pre-allocate from the untrusted count; grow as we parse.
        let mut transactions = Vec::new();
        let mut offset = CSDW_LEN;
        for _ in 0..transaction_count {
            let timestamp = le_u64(body, offset, "16PP194 intra-packet time stamp")?;
            offset += IPTS_LEN;

            // §11.2.4.3c IPDH: STATUS word first, then LENGTH word.
            let status = Pp194StatusWord(le_u16(body, offset, "16PP194 status word")?);
            let length_bytes = le_u16(body, offset + 2, "16PP194 length word")?;
            offset += IPDH_LEN;

            if length_bytes % 2 != 0 {
                return Err(Irig106Error::BadField {
                    field: "16PP194 length word",
                    value: u64::from(length_bytes),
                    reason: "transaction byte length is not word-aligned",
                });
            }
            let length = usize::from(length_bytes);
            let word_bytes = body
                .get(offset..offset + length)
                .ok_or(Irig106Error::Truncated {
                    context: "16PP194 transaction words",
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

            transactions.push(Pp194Transaction {
                timestamp,
                status,
                length_bytes,
                words,
            });
        }

        Ok(Ms1553Format2Body {
            transaction_count,
            transactions,
        })
    }
}
