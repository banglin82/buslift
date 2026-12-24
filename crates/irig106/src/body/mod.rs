//! Packet body model and data-type dispatch (§11.2.1.3, Table 11-4).
//!
//! This module defines the shared [`PacketBody`] enum, the [`IntraPacketHeader`]
//! helper used by the per-message data types, and the [`parse_body`] dispatch
//! entry point. The concrete decoders for MIL-STD-1553, time, and TMATS bodies
//! live in the sibling [`ms1553`], [`time_pkt`], and [`tmats`] modules; this
//! module wires them into [`PacketBody`] and [`parse_body`]. Data types this
//! crate does not decode fall back to [`PacketBody::Unparsed`].

#[cfg(feature = "arinc429")]
pub mod arinc429;
pub mod ms1553;
pub mod ms1553_fmt2;
pub mod time_pkt;
pub mod tmats;

use crate::bytes::le_u64;
use crate::error::{Irig106Error, Result};
use crate::packet::PacketHeader;

#[cfg(feature = "arinc429")]
pub use arinc429::{Arinc429Body, Arinc429Message, BusSpeed};
pub use ms1553::Ms1553Body;
pub use ms1553_fmt2::Ms1553Format2Body;
pub use time_pkt::TimeBody;
pub use tmats::TmatsBody;

/// Chapter 11 data-type identifiers (§11.2.1.1h, Table 11-4).
pub mod data_type {
    /// Computer-Generated Data, Format 1 — TMATS setup record (`0x01`).
    pub const COMPUTER_GENERATED_FORMAT_1_TMATS: u8 = 0x01;
    /// Time Data, Format 1 — RCC/GPS/RTC time (`0x11`).
    pub const TIME_FORMAT_1: u8 = 0x11;
    /// MIL-STD-1553 Data, Format 1 — MIL-STD-1553B data (`0x19`).
    pub const MIL_STD_1553_FORMAT_1: u8 = 0x19;
    /// MIL-STD-1553 Data, Format 2 — 16PP194 bus (`0x1A`).
    pub const MIL_STD_1553_FORMAT_2_16PP194: u8 = 0x1A;
    /// ARINC 429 Data, Format 0 — ARINC 429 bus words (`0x38`, §11.2.8).
    pub const ARINC_429_FORMAT_0: u8 = 0x38;
}

/// An intra-packet header (IPH): the per-element 8-byte intra-packet time stamp
/// (§11.2.1.3b) followed by a variable-size intra-packet data header
/// (IPDH, §11.2.1.3c).
///
/// The IPTS is interpreted using the same time source/format selected in the
/// packet flags. The IPDH layout is data-type specific (for MIL-STD-1553
/// Format 1 it is the block-status and gap-times words); this helper keeps the
/// raw timestamp plus up to four IPDH bytes so each body parser can name its
/// own fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IntraPacketHeader {
    /// 8-byte intra-packet time stamp (RTC or secondary-header time).
    pub timestamp: u64,
    /// Intra-packet data header bytes, little-endian, zero-extended to 32 bits.
    pub data_header: u32,
    /// Number of valid IPDH bytes represented in [`Self::data_header`].
    pub data_header_len: u8,
}

impl IntraPacketHeader {
    /// Maximum IPDH width this helper represents, in bytes.
    pub const MAX_DATA_HEADER_LEN: usize = 4;

    /// Parse an intra-packet header from the start of `body`: an 8-byte time
    /// stamp followed by `data_header_len` IPDH bytes.
    ///
    /// Returns the parsed header and the number of bytes consumed
    /// (`8 + data_header_len`). Returns [`Irig106Error::Unsupported`] if
    /// `data_header_len` exceeds [`Self::MAX_DATA_HEADER_LEN`], or
    /// [`Irig106Error::Truncated`] if `body` is too short. Never panics.
    pub fn parse(body: &[u8], data_header_len: usize) -> Result<(Self, usize)> {
        if data_header_len > Self::MAX_DATA_HEADER_LEN {
            return Err(Irig106Error::Unsupported {
                feature: "intra-packet data header wider than 4 bytes",
                value: u64::try_from(data_header_len).unwrap_or(u64::MAX),
            });
        }
        // `data_header_len <= 4` is guaranteed above, so this never saturates.
        let data_header_len_u8 = u8::try_from(data_header_len).unwrap_or(u8::MAX);
        let timestamp = le_u64(body, 0, "intra-packet time stamp")?;
        let ipdh = body
            .get(8..8 + data_header_len)
            .ok_or(Irig106Error::Truncated {
                context: "intra-packet data header",
                needed: 8 + data_header_len,
                available: body.len(),
            })?;
        let mut data_header: u32 = 0;
        for (i, &b) in ipdh.iter().enumerate() {
            data_header |= u32::from(b) << (8 * i);
        }
        Ok((
            IntraPacketHeader {
                timestamp,
                data_header,
                data_header_len: data_header_len_u8,
            },
            8 + data_header_len,
        ))
    }
}

/// A parsed Chapter 11 packet body (§11.2.1.3, Table 11-4).
///
/// The enum is `#[non_exhaustive]`. [`PacketBody::Unparsed`] is the fallback for
/// any data type this crate does not decode; callers should always handle it
/// and the non-exhaustive wildcard.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PacketBody {
    /// Raw, undecoded body bytes (channel-specific data + IPHs + data) for a
    /// data type this crate does not decode. Always available as a fallback.
    Unparsed {
        /// Packet data type (§11.2.1.1h).
        data_type: u8,
        /// The raw body bytes (trailer stripped).
        bytes: Vec<u8>,
    },
    /// MIL-STD-1553 Format 1 body (`0x19`, §11.2.4.2).
    Ms1553(Ms1553Body),
    /// MIL-STD-1553 Format 2 / 16PP194 body (`0x1A`, §11.2.4.3).
    Ms1553Pp194(Ms1553Format2Body),
    /// Time Data Format 1 body (`0x11`, §11.2.3.2).
    Time(TimeBody),
    /// Computer-Generated Format 1 / TMATS setup record body (`0x01`,
    /// §11.2.7.2).
    Tmats(TmatsBody),
    /// ARINC 429 Format 0 body (`0x38`, §11.2.8). Only present when the
    /// `arinc429` feature is enabled; otherwise `0x38` decodes to
    /// [`PacketBody::Unparsed`].
    #[cfg(feature = "arinc429")]
    Arinc429(Arinc429Body),
}

/// Dispatch a packet body to its data-type parser (§11.2.1.3, Table 11-4).
///
/// Decodes MIL-STD-1553 Format 1 (`0x19`), MIL-STD-1553 Format 2 / 16PP194
/// (`0x1A`), Time Format 1 (`0x11`), and Computer-Generated Format 1 / TMATS
/// (`0x01`). Every other data type yields [`PacketBody::Unparsed`] carrying the
/// raw bytes. The signature is stable so further data types can be added
/// without changing callers.
///
/// `body` must be the body bytes with the trailer stripped (as produced by
/// [`crate::reader::RawPacket::body`]).
pub fn parse_body(header: &PacketHeader, body: &[u8]) -> Result<PacketBody> {
    match header.data_type {
        data_type::MIL_STD_1553_FORMAT_1 => Ok(PacketBody::Ms1553(Ms1553Body::parse(body)?)),
        data_type::MIL_STD_1553_FORMAT_2_16PP194 => {
            Ok(PacketBody::Ms1553Pp194(Ms1553Format2Body::parse(body)?))
        }
        data_type::TIME_FORMAT_1 => Ok(PacketBody::Time(TimeBody::parse(body)?)),
        data_type::COMPUTER_GENERATED_FORMAT_1_TMATS => {
            Ok(PacketBody::Tmats(TmatsBody::parse(body)?))
        }
        #[cfg(feature = "arinc429")]
        data_type::ARINC_429_FORMAT_0 => Ok(PacketBody::Arinc429(Arinc429Body::parse(body)?)),
        other => Ok(PacketBody::Unparsed {
            data_type: other,
            bytes: body.to_vec(),
        }),
    }
}
