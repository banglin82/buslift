//! Chapter 11 packet serializer: the exact inverse of [`crate::PacketReader`]
//! (§11.2.1).
//!
//! [`PacketWriter`] assembles a single, structurally valid Chapter 11 packet
//! from its semantic parts — primary-header fields, an optional secondary
//! header time, a body, and a trailer checksum policy — and computes every
//! derived field the reader validates:
//!
//! - the 24-byte primary header with the `0xEB25` sync, packet flags, 48-bit
//!   RTC, and a correct 16-bit header checksum (§11.2.1.1, Figure 11-1);
//! - the optional 12-byte secondary header with a correct 16-bit checksum
//!   (§11.2.1.2, Figures 11-4/5/6);
//! - the trailer: filler that aligns the packet to a four-byte boundary plus
//!   an 8/16/32-bit data checksum (§11.2.1.4, Figures 11-2/11-3).
//!
//! The result satisfies the round-trip contract: feeding [`PacketWriter::to_vec`]
//! output back through [`crate::PacketReader`] yields a [`crate::RawPacket`]
//! whose header, secondary header, and body equal the writer's inputs (with the
//! RTC reduced to its low 48 bits). The `fuzz_ch11_roundtrip` target asserts
//! this for arbitrary inputs.

use crate::packet::{ChecksumType, HEADER_LEN, PacketHeader, SYNC_PATTERN, SecondaryTimeFormat};
use crate::secondary::{SECONDARY_HEADER_LEN, SecondaryHeader, SecondaryTime};
use crate::time::RTC_MAX;
use crate::trailer::compute_data_checksum;

/// Serializes one Chapter 11 packet (§11.2.1); the inverse of
/// [`crate::PacketReader`].
///
/// Construct with [`PacketWriter::new`], attach an optional secondary header
/// and trailer checksum, then call [`PacketWriter::to_vec`]. Lengths, filler,
/// and all three checksums are computed automatically.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacketWriter {
    channel_id: u16,
    data_type: u8,
    data_type_version: u8,
    sequence_number: u8,
    rtc: u64,
    secondary: Option<SecondaryTime>,
    ipts_from_secondary: bool,
    rtc_sync_error: bool,
    data_overflow: bool,
    checksum_type: ChecksumType,
    body: Vec<u8>,
}

impl PacketWriter {
    /// Begin a packet for `channel_id` carrying a `data_type` body
    /// (§11.2.1.1b, §11.2.1.1h) at relative time `rtc` (§11.2.1.1i).
    ///
    /// The RTC is reduced to its low 48 bits when serialized. Defaults: no
    /// secondary header, intra-packet time stamps sourced from the packet RTC,
    /// no error flags, and no data checksum. The `body` is the channel-specific
    /// data, intra-packet headers, and data (§11.2.1.3) — exactly the bytes the
    /// reader exposes as [`crate::RawPacket::body`].
    #[must_use]
    pub fn new(channel_id: u16, data_type: u8, rtc: u64, body: Vec<u8>) -> Self {
        PacketWriter {
            channel_id,
            data_type,
            data_type_version: 0,
            sequence_number: 0,
            rtc,
            secondary: None,
            ipts_from_secondary: false,
            rtc_sync_error: false,
            data_overflow: false,
            checksum_type: ChecksumType::None,
            body,
        }
    }

    /// Set the data-type version / RCC release nibble (§11.2.1.1e).
    #[must_use]
    pub const fn with_data_type_version(mut self, version: u8) -> Self {
        self.data_type_version = version;
        self
    }

    /// Set the per-channel sequence number (§11.2.1.1f).
    #[must_use]
    pub const fn with_sequence_number(mut self, sequence_number: u8) -> Self {
        self.sequence_number = sequence_number;
        self
    }

    /// Attach a secondary header carrying `time`, setting packet-flags bit 7 and
    /// the time-format bits 3-2 accordingly (§11.2.1.2, §11.2.1.1g).
    #[must_use]
    pub const fn with_secondary_time(mut self, time: SecondaryTime) -> Self {
        self.secondary = Some(time);
        self
    }

    /// Select intra-packet time stamps from the secondary header time rather
    /// than the packet RTC (packet-flags bit 6, §11.2.1.1g). Only meaningful
    /// when a secondary header is present.
    #[must_use]
    pub const fn with_ipts_from_secondary(mut self, yes: bool) -> Self {
        self.ipts_from_secondary = yes;
        self
    }

    /// Set the RTC-sync-error flag (packet-flags bit 5, §11.2.1.1g).
    #[must_use]
    pub const fn with_rtc_sync_error(mut self, yes: bool) -> Self {
        self.rtc_sync_error = yes;
        self
    }

    /// Set the data-overflow-error flag (packet-flags bit 4, §11.2.1.1g).
    #[must_use]
    pub const fn with_data_overflow(mut self, yes: bool) -> Self {
        self.data_overflow = yes;
        self
    }

    /// Select the trailer data-checksum width (packet-flags bits 1-0,
    /// §11.2.1.1g, §11.2.1.4).
    #[must_use]
    pub const fn with_checksum(mut self, checksum_type: ChecksumType) -> Self {
        self.checksum_type = checksum_type;
        self
    }

    /// The time format encoded in the packet flags, derived from the attached
    /// secondary time (Chapter 4 when none is attached).
    fn secondary_time_format(&self) -> SecondaryTimeFormat {
        match self.secondary {
            Some(SecondaryTime::Chapter4 { .. }) | None => {
                SecondaryTimeFormat::Chapter4BinaryWeighted
            }
            Some(SecondaryTime::Ieee1588 { .. }) => SecondaryTimeFormat::Ieee1588,
            Some(SecondaryTime::Ertc { .. }) => SecondaryTimeFormat::Ertc,
            Some(SecondaryTime::Reserved { .. }) => SecondaryTimeFormat::Reserved,
        }
    }

    /// Assemble the 8-bit packet-flags field (§11.2.1.1g, Figure 11-1).
    fn flags_byte(&self) -> u8 {
        let mut flags: u8 = 0;
        if self.secondary.is_some() {
            flags |= 0b1000_0000;
        }
        if self.ipts_from_secondary {
            flags |= 0b0100_0000;
        }
        if self.rtc_sync_error {
            flags |= 0b0010_0000;
        }
        if self.data_overflow {
            flags |= 0b0001_0000;
        }
        let fmt_bits: u8 = match self.secondary_time_format() {
            SecondaryTimeFormat::Chapter4BinaryWeighted => 0b00,
            SecondaryTimeFormat::Ieee1588 => 0b01,
            SecondaryTimeFormat::Ertc => 0b10,
            SecondaryTimeFormat::Reserved => 0b11,
        };
        flags |= fmt_bits << 2;
        let csum_bits: u8 = match self.checksum_type {
            ChecksumType::None => 0b00,
            ChecksumType::Eight => 0b01,
            ChecksumType::Sixteen => 0b10,
            ChecksumType::ThirtyTwo => 0b11,
        };
        flags |= csum_bits;
        flags
    }

    /// Serialize the attached secondary time into its 8-byte little-endian time
    /// field: least-significant long word first (Table 11-2). The inverse of
    /// [`SecondaryHeader::parse_with`].
    fn secondary_time_bytes(time: SecondaryTime) -> [u8; 8] {
        let raw = match time {
            SecondaryTime::Chapter4 { raw } | SecondaryTime::Reserved { raw } => raw,
            SecondaryTime::Ertc { ticks } => ticks,
            // IEEE 1588: nanoseconds in the LSLW, seconds in the MSLW
            // (Figure 11-5).
            SecondaryTime::Ieee1588 {
                seconds,
                nanoseconds,
            } => u64::from(seconds) << 32 | u64::from(nanoseconds),
        };
        raw.to_le_bytes()
    }

    /// The body offset (after the primary and optional secondary headers).
    fn body_offset(&self) -> usize {
        if self.secondary.is_some() {
            HEADER_LEN + SECONDARY_HEADER_LEN
        } else {
            HEADER_LEN
        }
    }

    /// Total serialized packet length in bytes, including filler that aligns the
    /// packet to a four-byte boundary (§11.2.1.1c, §11.2.1.4).
    #[must_use]
    pub fn packet_length(&self) -> usize {
        let base = self.body_offset() + self.body.len() + self.checksum_type.len_bytes();
        base + filler_len(base)
    }

    /// Serialize the packet, appending its bytes to `out`.
    ///
    /// The output is always a non-empty, four-byte-aligned byte sequence that
    /// [`crate::PacketReader`] parses back into an equal packet.
    pub fn write_to(&self, out: &mut Vec<u8>) {
        let body_offset = self.body_offset();
        let checksum_len = self.checksum_type.len_bytes();
        let base = body_offset + self.body.len() + checksum_len;
        let filler = filler_len(base);
        let packet_length = base + filler;
        // `data_length` is the valid body only, excluding filler and checksum
        // (§11.2.1.1d).
        let data_length = u32::try_from(self.body.len()).unwrap_or(u32::MAX);
        let packet_length_u32 = u32::try_from(packet_length).unwrap_or(u32::MAX);

        let start = out.len();
        // --- primary header (24 bytes, §11.2.1.1) ---
        out.extend_from_slice(&SYNC_PATTERN.to_le_bytes()); // 0..2
        out.extend_from_slice(&self.channel_id.to_le_bytes()); // 2..4
        out.extend_from_slice(&packet_length_u32.to_le_bytes()); // 4..8
        out.extend_from_slice(&data_length.to_le_bytes()); // 8..12
        out.push(self.data_type_version); // 12
        out.push(self.sequence_number); // 13
        out.push(self.flags_byte()); // 14
        out.push(self.data_type); // 15
        let rtc = self.rtc & RTC_MAX;
        out.extend_from_slice(&rtc.to_le_bytes()[0..6]); // 16..22
        out.extend_from_slice(&[0, 0]); // 22..24 checksum placeholder

        // Header checksum over the 24-byte header excluding the checksum word.
        let header_checksum =
            PacketHeader::compute_header_checksum(&out[start..start + HEADER_LEN]).unwrap_or(0);
        out[start + 22] = header_checksum.to_le_bytes()[0];
        out[start + 23] = header_checksum.to_le_bytes()[1];

        // --- optional secondary header (12 bytes, §11.2.1.2) ---
        if let Some(time) = self.secondary {
            let sec_start = out.len();
            out.extend_from_slice(&Self::secondary_time_bytes(time)); // 0..8
            out.extend_from_slice(&[0, 0]); // 8..10 reserved
            out.extend_from_slice(&[0, 0]); // 10..12 checksum placeholder
            let sec_checksum = SecondaryHeader::compute_checksum(
                &out[sec_start..sec_start + SECONDARY_HEADER_LEN],
            )
            .unwrap_or(0);
            out[sec_start + 10] = sec_checksum.to_le_bytes()[0];
            out[sec_start + 11] = sec_checksum.to_le_bytes()[1];
        }

        // --- body + filler + data checksum (§11.2.1.3, §11.2.1.4) ---
        out.extend_from_slice(&self.body);
        out.extend(std::iter::repeat_n(0u8, filler));
        // The data checksum covers the body plus filler.
        let region = &out[start + body_offset..start + body_offset + self.body.len() + filler];
        let checksum = compute_data_checksum(region, self.checksum_type);
        match checksum {
            crate::trailer::DataChecksum::None => {}
            crate::trailer::DataChecksum::Eight(v) => out.push(v),
            crate::trailer::DataChecksum::Sixteen(v) => out.extend_from_slice(&v.to_le_bytes()),
            crate::trailer::DataChecksum::ThirtyTwo(v) => out.extend_from_slice(&v.to_le_bytes()),
        }
    }

    /// Serialize the packet to a freshly allocated `Vec<u8>`.
    #[must_use]
    pub fn to_vec(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.packet_length());
        self.write_to(&mut out);
        out
    }
}

/// Bytes of zero filler needed to round `base` up to a four-byte boundary
/// (§11.2.1.1c).
const fn filler_len(base: usize) -> usize {
    (4 - base % 4) % 4
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::IptsSource;
    use crate::reader::PacketReader;

    fn read_one(bytes: &[u8]) -> crate::RawPacket<'_> {
        let mut reader = PacketReader::new(bytes);
        reader.next().expect("one packet").expect("packet parses")
    }

    #[test]
    fn minimal_packet_round_trips() {
        let body = vec![0x01, 0x02, 0x03, 0x04];
        let writer = PacketWriter::new(0x0420, 0x09, 0x1234_5678_9ABC, body.clone());
        let bytes = writer.to_vec();
        assert_eq!(bytes.len() % 4, 0, "packet length is four-byte aligned");

        let packet = read_one(&bytes);
        let header = packet.header();
        assert_eq!(header.channel_id, 0x0420);
        assert_eq!(header.data_type, 0x09);
        assert_eq!(header.rtc, 0x1234_5678_9ABC);
        assert_eq!(header.packet_length as usize, bytes.len());
        assert_eq!(header.data_length as usize, body.len());
        assert!(packet.secondary_header().is_none());
        assert_eq!(packet.body(), &body[..]);
    }

    #[test]
    fn body_needing_filler_round_trips() {
        // 5-byte body forces 3 bytes of filler to reach a 4-byte boundary.
        let body = vec![0xAA, 0xBB, 0xCC, 0xDD, 0xEE];
        let writer = PacketWriter::new(1, 0x09, 10, body.clone());
        let bytes = writer.to_vec();
        assert_eq!(bytes.len() % 4, 0);
        let packet = read_one(&bytes);
        assert_eq!(packet.body(), &body[..]);
        assert_eq!(packet.header().data_length as usize, body.len());
    }

    #[test]
    fn all_checksum_widths_verify() {
        for kind in [
            ChecksumType::None,
            ChecksumType::Eight,
            ChecksumType::Sixteen,
            ChecksumType::ThirtyTwo,
        ] {
            let body = vec![0x10, 0x20, 0x30, 0x40, 0x50, 0x60];
            let writer = PacketWriter::new(7, 0x09, 99, body.clone()).with_checksum(kind);
            let bytes = writer.to_vec();
            // Default reader verifies all checksums; parsing proves they match.
            let packet = read_one(&bytes);
            assert_eq!(packet.header().flags.checksum_type(), kind);
            assert_eq!(packet.body(), &body[..]);
        }
    }

    #[test]
    fn ieee1588_secondary_header_round_trips() {
        let time = SecondaryTime::Ieee1588 {
            seconds: 0x1122_3344,
            nanoseconds: 0x0055_6677,
        };
        let writer = PacketWriter::new(2, 0x11, 0xDEAD, vec![1, 2, 3, 4])
            .with_secondary_time(time)
            .with_ipts_from_secondary(true)
            .with_checksum(ChecksumType::Sixteen);
        let bytes = writer.to_vec();
        let packet = read_one(&bytes);
        assert_eq!(packet.secondary_header().map(|s| s.time), Some(time));
        assert_eq!(
            packet.header().flags.secondary_time_format(),
            SecondaryTimeFormat::Ieee1588
        );
        assert_eq!(
            packet.header().flags.ipts_source(),
            IptsSource::SecondaryHeaderTime
        );
    }

    #[test]
    fn chapter4_and_ertc_secondary_round_trip() {
        for time in [
            SecondaryTime::Chapter4 {
                raw: 0x0123_4567_89AB_CDEF,
            },
            SecondaryTime::Ertc {
                ticks: 0xFEDC_BA98_7654_3210,
            },
        ] {
            let writer = PacketWriter::new(3, 0x09, 1, vec![9, 9]).with_secondary_time(time);
            let bytes = writer.to_vec();
            let packet = read_one(&bytes);
            assert_eq!(packet.secondary_header().map(|s| s.time), Some(time));
        }
    }

    #[test]
    fn error_flags_round_trip() {
        let writer = PacketWriter::new(1, 0x09, 0, vec![0, 0, 0, 0])
            .with_rtc_sync_error(true)
            .with_data_overflow(true);
        let bytes = writer.to_vec();
        let packet = read_one(&bytes);
        assert!(packet.header().flags.rtc_sync_error());
        assert!(packet.header().flags.data_overflow());
    }

    #[test]
    fn empty_body_is_valid() {
        let writer = PacketWriter::new(1, 0x00, 0, Vec::new());
        let bytes = writer.to_vec();
        assert_eq!(bytes.len(), HEADER_LEN);
        let packet = read_one(&bytes);
        assert_eq!(packet.body().len(), 0);
    }

    #[test]
    fn rtc_is_reduced_to_48_bits() {
        let writer = PacketWriter::new(1, 0x09, u64::MAX, vec![0, 0, 0, 0]);
        let packet_bytes = writer.to_vec();
        let packet = read_one(&packet_bytes);
        assert_eq!(packet.header().rtc, RTC_MAX);
    }
}
