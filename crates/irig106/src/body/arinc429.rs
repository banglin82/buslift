//! ARINC 429 Bus Data Packet, Format 0 body (data type `0x38`, §11.2.8).
//!
//! The body begins with a channel-specific data word (CSDW) carrying the count
//! of ARINC 429 messages in the packet (§11.2.8.1, Figure 11-41), followed by
//! one fixed 8-byte entry per message: a 4-byte intra-packet header (IPH) and
//! the raw 4-byte ARINC 429 word (§11.2.8.2, Table 11-32). The IPH records the
//! inter-word gap time, the bus speed, per-word parity/format error flags, and
//! the bus number on the channel.
//!
//! This module decodes the *framing* and per-message metadata only: it surfaces
//! each message's gap time, bus speed, error flags, and bus number alongside
//! the raw [`Arinc429Word`]. Interpreting the word's payload (BNR/BCD/discrete
//! engineering values) is the job of the `arinc-429` crate's interpreter
//! modules, which consume [`Arinc429Message::word`]; this parser deliberately
//! does not reach into those.

use crate::bytes::le_u32;
use crate::csdw::{CSDW_LEN, Csdw};
use crate::error::{Irig106Error, Result};
use arinc_429::Arinc429Word;

/// Length in bytes of the per-message intra-packet header (§11.2.8.2).
pub const IPH_LEN: usize = 4;
/// Length in bytes of a single ARINC 429 data word (§11.2.8.2).
pub const WORD_LEN: usize = 4;
/// Total length in bytes of one message entry: IPH + data word (§11.2.8.2).
pub const MESSAGE_LEN: usize = IPH_LEN + WORD_LEN;

/// ARINC 429 bus speed, from the intra-packet header speed bit (§11.2.8.2,
/// Table 11-32).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BusSpeed {
    /// `0` — low-speed bus (12.5 kbit/s nominal, §2.5.1.2).
    Low,
    /// `1` — high-speed bus (100 kbit/s, §2.5.1.1).
    High,
}

/// One ARINC 429 message recovered from the packet (§11.2.8.2, Table 11-32).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Arinc429Message {
    /// Gap time (IPH bits 0-19): time between the start of the preceding bus
    /// word and the start of this one, in 0.1 µs increments (§11.2.8.2).
    pub gap_time: u32,
    /// Bus speed for this word (IPH bit 21, §11.2.8.2).
    pub bus_speed: BusSpeed,
    /// Parity-error flag (IPH bit 22): the recorder observed a parity error on
    /// the captured word (§11.2.8.2).
    pub parity_error: bool,
    /// Format-error flag (IPH bit 23): the recorder observed a format/encoding
    /// error on the captured word (§11.2.8.2).
    pub format_error: bool,
    /// Bus number on the channel (IPH bits 24-31): which ARINC 429 bus the word
    /// was captured from (§11.2.8.2).
    pub bus_num: u8,
    /// The raw 32-bit ARINC 429 word as captured (§11.2.8.2). Field accessors
    /// (label, SDI, SSM, parity) live on [`Arinc429Word`].
    pub word: Arinc429Word,
}

/// A decoded ARINC 429 Format 0 packet body (data type `0x38`, §11.2.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arinc429Body {
    /// Number of messages declared in the CSDW (bits 0-15, §11.2.8.1).
    pub message_count: u32,
    /// The decoded messages, in packet order.
    pub messages: Vec<Arinc429Message>,
}

impl Arinc429Body {
    /// Parse an ARINC 429 Format 0 body (§11.2.8) from the trailer-stripped
    /// packet body bytes (CSDW + per-message IPH + ARINC 429 word).
    ///
    /// Bounds-safe: returns [`Irig106Error::Truncated`] if the CSDW or any
    /// declared message runs past the body. Trailing bytes beyond the declared
    /// messages are ignored. Never panics, even on a hostile message count.
    pub fn parse(body: &[u8]) -> Result<Self> {
        let csdw = Csdw::parse(body)?;
        // CSDW bits 0-15: message count (§11.2.8.1, Figure 11-41).
        let message_count = csdw.field(0, 16);

        // Do not pre-allocate from the untrusted count; grow as messages parse.
        let mut messages = Vec::new();
        let mut offset = CSDW_LEN;
        for _ in 0..message_count {
            // Intra-packet header (§11.2.8.2, Table 11-32), little-endian.
            let iph = le_u32(body, offset, "ARINC 429 intra-packet header")?;
            offset += IPH_LEN;

            // bits 0-19: gap time (0.1 µs increments).
            let gap_time = iph & 0x000F_FFFF;
            // bit 21: bus speed (0 = low, 1 = high).
            let bus_speed = if iph & (1 << 21) != 0 {
                BusSpeed::High
            } else {
                BusSpeed::Low
            };
            // bit 22: parity error; bit 23: format error.
            let parity_error = iph & (1 << 22) != 0;
            let format_error = iph & (1 << 23) != 0;
            // bits 24-31: bus number (the most-significant byte).
            let bus_num = iph.to_le_bytes()[3];

            // ARINC 429 data word (§11.2.8.2): byte 0 is on-wire bits 1-8
            // (the label), matching `Arinc429Word::from_le_bytes`.
            let word_bytes =
                body.get(offset..offset + WORD_LEN)
                    .ok_or(Irig106Error::Truncated {
                        context: "ARINC 429 data word",
                        needed: offset + WORD_LEN,
                        available: body.len(),
                    })?;
            offset += WORD_LEN;
            let word = Arinc429Word::from_le_bytes([
                word_bytes[0],
                word_bytes[1],
                word_bytes[2],
                word_bytes[3],
            ]);

            messages.push(Arinc429Message {
                gap_time,
                bus_speed,
                parity_error,
                format_error,
                bus_num,
                word,
            });
        }

        Ok(Arinc429Body {
            message_count,
            messages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Assemble a CSDW + one message entry into body bytes.
    ///
    /// `iph` is the raw 32-bit intra-packet header; `word` the raw 32-bit
    /// ARINC 429 word. Both are appended little-endian (§11.2.8.2).
    fn push_message(body: &mut Vec<u8>, iph: u32, word: u32) {
        body.extend_from_slice(&iph.to_le_bytes());
        body.extend_from_slice(&word.to_le_bytes());
    }

    #[test]
    fn parses_csdw_count_and_per_message_metadata() {
        // CSDW: message count = 2 (bits 0-15); bits 16-31 reserved/zero.
        let mut body = 2u32.to_le_bytes().to_vec();

        // Message 1 IPH: gap_time = 0x12345 (bits 0-19), high speed (bit 21),
        // no parity/format error, bus_num = 0x07 (bits 24-31).
        let iph1 = 0x0001_2345 | (1 << 21) | (0x07 << 24);
        // ARINC word for conventional label 0o310: on the wire the low byte is
        // the bit-reversed label, so on-wire bits 1-8 = 0o310.reverse_bits().
        let on_wire_label = 0o310u8.reverse_bits();
        let word1 = u32::from(on_wire_label);
        push_message(&mut body, iph1, word1);

        // Message 2 IPH: gap_time = 0x000AB, low speed (bit 21 clear), parity
        // error (bit 22) and format error (bit 23) set, bus_num = 0x02.
        let iph2 = 0x0000_00AB | (1 << 22) | (1 << 23) | (0x02 << 24);
        let word2 = 0x1234_5678u32;
        push_message(&mut body, iph2, word2);

        let decoded = Arinc429Body::parse(&body).unwrap();
        assert_eq!(decoded.message_count, 2);
        assert_eq!(decoded.messages.len(), 2);

        let m1 = &decoded.messages[0];
        assert_eq!(m1.gap_time, 0x0001_2345);
        assert_eq!(m1.bus_speed, BusSpeed::High);
        assert!(!m1.parity_error);
        assert!(!m1.format_error);
        assert_eq!(m1.bus_num, 0x07);
        assert_eq!(m1.word.label(), 0o310);

        let m2 = &decoded.messages[1];
        assert_eq!(m2.gap_time, 0x0000_00AB);
        assert_eq!(m2.bus_speed, BusSpeed::Low);
        assert!(m2.parity_error);
        assert!(m2.format_error);
        assert_eq!(m2.bus_num, 0x02);
        assert_eq!(m2.word.raw(), 0x1234_5678);
    }

    #[test]
    fn empty_packet_has_no_messages() {
        // CSDW message count = 0: a valid, empty ARINC 429 packet.
        let body = 0u32.to_le_bytes();
        let decoded = Arinc429Body::parse(&body).unwrap();
        assert_eq!(decoded.message_count, 0);
        assert_eq!(decoded.messages.len(), 0);
    }

    #[test]
    fn truncated_csdw_is_reported() {
        // Fewer than 4 bytes cannot hold the CSDW.
        let err = Arinc429Body::parse(&[0x00, 0x01]).unwrap_err();
        assert!(matches!(err, Irig106Error::Truncated { .. }));
    }

    #[test]
    fn truncated_message_is_reported_not_panicked() {
        // CSDW declares 3 messages but the body only holds one full entry.
        let mut body = 3u32.to_le_bytes().to_vec();
        push_message(&mut body, 0, 0x0000_00FF);
        // Add a partial second entry (only 5 of 8 bytes).
        body.extend_from_slice(&[0, 0, 0, 0, 0]);

        let err = Arinc429Body::parse(&body).unwrap_err();
        assert!(matches!(err, Irig106Error::Truncated { .. }));
    }

    #[test]
    fn trailing_bytes_beyond_declared_messages_are_ignored() {
        // CSDW declares 1 message; extra trailing pad must not be decoded.
        let mut body = 1u32.to_le_bytes().to_vec();
        push_message(&mut body, 0x0000_0001 | (0x05 << 24), 0x00AB_CDEF);
        body.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]); // ignored pad

        let decoded = Arinc429Body::parse(&body).unwrap();
        assert_eq!(decoded.message_count, 1);
        assert_eq!(decoded.messages.len(), 1);
        assert_eq!(decoded.messages[0].bus_num, 0x05);
        assert_eq!(decoded.messages[0].word.raw(), 0x00AB_CDEF);
    }
}
