//! Chapter 11 primary packet header (§11.2.1.1, Figure 11-1 / Table 11-2).
//!
//! The header is a fixed 24-byte, little-endian structure that prefixes every
//! Chapter 11 packet. This module parses and validates it and exposes typed
//! accessors for the packet-flags bitfield.

use crate::bytes::{le_u16, le_u32, le_u48};
use crate::error::{ChecksumKind, Irig106Error, Result};

/// The mandatory packet sync pattern (§11.2.1.1a).
pub const SYNC_PATTERN: u16 = 0xEB25;

/// Fixed length of the primary packet header in bytes (§11.2.1.1).
pub const HEADER_LEN: usize = 24;

/// [`HEADER_LEN`] as a `u32`, for comparison against header length fields.
const HEADER_LEN_U32: u32 = 24;

/// Type of trailing data checksum, encoded in packet-flags bits 1-0
/// (§11.2.1.1g, Figure 11-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChecksumType {
    /// `00` — no data checksum present.
    None,
    /// `01` — 8-bit data checksum.
    Eight,
    /// `10` — 16-bit data checksum.
    Sixteen,
    /// `11` — 32-bit data checksum.
    ThirtyTwo,
}

impl ChecksumType {
    /// Number of trailer bytes occupied by this checksum (§11.2.1.4).
    #[must_use]
    pub const fn len_bytes(self) -> usize {
        match self {
            ChecksumType::None => 0,
            ChecksumType::Eight => 1,
            ChecksumType::Sixteen => 2,
            ChecksumType::ThirtyTwo => 4,
        }
    }
}

/// Time format carried by the optional secondary header, encoded in
/// packet-flags bits 3-2 (§11.2.1.1g, Figures 11-4/5/6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecondaryTimeFormat {
    /// `00` — IRIG 106 Chapter 4 binary-weighted 48-bit time (Figure 11-4).
    Chapter4BinaryWeighted,
    /// `01` — IEEE 1588 time (Figure 11-5).
    Ieee1588,
    /// `10` — 64-bit extended relative time counter, 1-ns resolution
    /// (Figure 11-6).
    Ertc,
    /// `11` — reserved.
    Reserved,
}

/// Source of intra-packet time stamps, from packet-flags bit 6 (§11.2.1.1g).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IptsSource {
    /// `0` — intra-packet time stamps use the packet header 48-bit RTC.
    PacketRtc,
    /// `1` — intra-packet time stamps use the secondary header time
    /// (requires the secondary header to be present).
    SecondaryHeaderTime,
}

/// Typed view over the 8-bit packet flags field (§11.2.1.1g, Figure 11-1).
///
/// Bit layout (msb-first):
/// - bit 7: secondary header present;
/// - bit 6: intra-packet time stamp source;
/// - bit 5: RTC sync error;
/// - bit 4: data overflow error;
/// - bits 3-2: secondary header time format;
/// - bits 1-0: data checksum type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PacketFlags(pub u8);

impl PacketFlags {
    /// Bit 7 — `true` if a packet secondary header follows the primary header.
    #[must_use]
    pub const fn secondary_header_present(self) -> bool {
        self.0 & 0b1000_0000 != 0
    }

    /// Bit 6 — source of intra-packet time stamps.
    #[must_use]
    pub const fn ipts_source(self) -> IptsSource {
        if self.0 & 0b0100_0000 != 0 {
            IptsSource::SecondaryHeaderTime
        } else {
            IptsSource::PacketRtc
        }
    }

    /// Bit 5 — `true` if the RTC was not synchronized to its time source.
    #[must_use]
    pub const fn rtc_sync_error(self) -> bool {
        self.0 & 0b0010_0000 != 0
    }

    /// Bit 4 — `true` if a data overflow was detected creating this packet.
    #[must_use]
    pub const fn data_overflow(self) -> bool {
        self.0 & 0b0001_0000 != 0
    }

    /// Bits 3-2 — secondary header time format.
    #[must_use]
    pub const fn secondary_time_format(self) -> SecondaryTimeFormat {
        match (self.0 >> 2) & 0b11 {
            0b00 => SecondaryTimeFormat::Chapter4BinaryWeighted,
            0b01 => SecondaryTimeFormat::Ieee1588,
            0b10 => SecondaryTimeFormat::Ertc,
            _ => SecondaryTimeFormat::Reserved,
        }
    }

    /// Bits 1-0 — data checksum type carried in the packet trailer.
    #[must_use]
    pub const fn checksum_type(self) -> ChecksumType {
        match self.0 & 0b11 {
            0b00 => ChecksumType::None,
            0b01 => ChecksumType::Eight,
            0b10 => ChecksumType::Sixteen,
            _ => ChecksumType::ThirtyTwo,
        }
    }
}

/// Parsed Chapter 11 primary packet header (§11.2.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketHeader {
    /// Channel ID identifying the data source (§11.2.1.1b).
    pub channel_id: u16,
    /// Total packet length in bytes, including header, optional secondary
    /// header, body, filler, and data checksum (§11.2.1.1c). Always a
    /// multiple of four.
    pub packet_length: u32,
    /// Valid data length in bytes: channel-specific data, IPHs, and data,
    /// excluding trailer filler and data checksum (§11.2.1.1d).
    pub data_length: u32,
    /// Data type version / RCC release (§11.2.1.1e).
    pub data_type_version: u8,
    /// Per-channel sequence number (§11.2.1.1f).
    pub sequence_number: u8,
    /// Packet flags bitfield (§11.2.1.1g).
    pub flags: PacketFlags,
    /// Data type identifying the body format (§11.2.1.1h, Table 11-4).
    pub data_type: u8,
    /// 48-bit 10-MHz relative time counter (§11.2.1.1i), stored in the low
    /// 48 bits of the `u64`.
    pub rtc: u64,
    /// Stored 16-bit header checksum (§11.2.1.1j).
    pub header_checksum: u16,
}

impl PacketHeader {
    /// Compute the 16-bit header checksum: the arithmetic sum (mod 2^16) of all
    /// 16-bit little-endian words in the 24-byte header *excluding* the
    /// checksum word itself (§11.2.1.1j).
    ///
    /// `header` must be at least [`HEADER_LEN`] bytes; only the first 24 are
    /// considered. Shorter input yields [`Irig106Error::Truncated`].
    pub fn compute_header_checksum(header: &[u8]) -> Result<u16> {
        let words = header.get(0..HEADER_LEN).ok_or(Irig106Error::Truncated {
            context: "packet header",
            needed: HEADER_LEN,
            available: header.len(),
        })?;
        // 12 words total; sum the first 11 (offsets 0..22), skip the checksum
        // word at offset 22.
        let mut sum: u16 = 0;
        for pair in words[..HEADER_LEN - 2].as_chunks::<2>().0 {
            sum = sum.wrapping_add(u16::from_le_bytes([pair[0], pair[1]]));
        }
        Ok(sum)
    }

    /// Parse and validate a primary packet header from the start of `buf`.
    ///
    /// Validates the sync pattern (§11.2.1.1a), that the packet length is a
    /// non-zero multiple of four no smaller than the header (§11.2.1.1c), and
    /// the header checksum (§11.2.1.1j). Returns a structured
    /// [`Irig106Error`] for any malformed input; never panics.
    pub fn parse(buf: &[u8]) -> Result<Self> {
        Self::parse_with(buf, true)
    }

    /// Parse a primary packet header without verifying the header checksum.
    ///
    /// Still validates the sync pattern and packet-length constraints
    /// (§11.2.1.1a, §11.2.1.1c). Useful for lenient readers that tolerate
    /// checksum errors. Never panics.
    pub fn parse_unchecked(buf: &[u8]) -> Result<Self> {
        Self::parse_with(buf, false)
    }

    /// Parse a primary packet header, optionally verifying the header checksum.
    pub fn parse_with(buf: &[u8], verify_checksum: bool) -> Result<Self> {
        let sync = le_u16(buf, 0, "packet sync pattern")?;
        if sync != SYNC_PATTERN {
            return Err(Irig106Error::BadSync { found: sync });
        }
        let channel_id = le_u16(buf, 2, "channel id")?;
        let packet_length = le_u32(buf, 4, "packet length")?;
        let data_length = le_u32(buf, 8, "data length")?;
        // buf must be long enough for the whole fixed header before we touch
        // the remaining single-byte fields.
        let header = buf.get(0..HEADER_LEN).ok_or(Irig106Error::Truncated {
            context: "packet header",
            needed: HEADER_LEN,
            available: buf.len(),
        })?;
        let data_type_version = header[12];
        let sequence_number = header[13];
        let flags = PacketFlags(header[14]);
        let data_type = header[15];
        let rtc = le_u48(buf, 16, "relative time counter")?;
        let header_checksum = le_u16(buf, 22, "header checksum")?;

        if packet_length < HEADER_LEN_U32 {
            return Err(Irig106Error::BadField {
                field: "packet length",
                value: u64::from(packet_length),
                reason: "smaller than the 24-byte header",
            });
        }
        if packet_length % 4 != 0 {
            return Err(Irig106Error::BadField {
                field: "packet length",
                value: u64::from(packet_length),
                reason: "not a multiple of four",
            });
        }

        if verify_checksum {
            let computed = Self::compute_header_checksum(header)?;
            if computed != header_checksum {
                return Err(Irig106Error::BadChecksum {
                    kind: ChecksumKind::Header,
                    computed: u64::from(computed),
                    stored: u64::from(header_checksum),
                });
            }
        }

        Ok(PacketHeader {
            channel_id,
            packet_length,
            data_length,
            data_type_version,
            sequence_number,
            flags,
            data_type,
            rtc,
            header_checksum,
        })
    }

    /// Byte offset at which the packet body begins (after the primary header
    /// and the optional secondary header).
    #[must_use]
    pub const fn body_offset(self) -> usize {
        if self.flags.secondary_header_present() {
            HEADER_LEN + crate::secondary::SECONDARY_HEADER_LEN
        } else {
            HEADER_LEN
        }
    }
}
