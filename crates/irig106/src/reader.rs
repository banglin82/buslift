//! Streaming packet reader over an in-memory byte slice (§11.2.1).
//!
//! [`PacketReader`] iterates the Chapter 11 packets in a `&[u8]`, yielding a
//! [`RawPacket`] per packet (parsed primary header, optional secondary header,
//! and the trailer-stripped body). It is bounds-safe and never panics on
//! arbitrary input, and it can resynchronize on the `0xEB25` sync pattern so a
//! single corrupt packet does not abort the whole stream.

use crate::error::{Irig106Error, Result};
use crate::packet::{HEADER_LEN, PacketHeader, SYNC_PATTERN};
use crate::secondary::SecondaryHeader;
use crate::trailer::verify_data_checksum;

/// One parsed packet borrowed from the reader's backing slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawPacket<'a> {
    header: PacketHeader,
    secondary_header: Option<SecondaryHeader>,
    body: &'a [u8],
}

impl<'a> RawPacket<'a> {
    /// The parsed primary packet header (§11.2.1.1).
    #[must_use]
    pub const fn header(&self) -> &PacketHeader {
        &self.header
    }

    /// The optional packet secondary header (§11.2.1.2), if present.
    #[must_use]
    pub const fn secondary_header(&self) -> Option<&SecondaryHeader> {
        self.secondary_header.as_ref()
    }

    /// The packet body: channel-specific data, intra-packet headers, and data
    /// (§11.2.1.3), with the trailer (filler + data checksum) stripped. Its
    /// length equals the header's data-length field (§11.2.1.1d).
    #[must_use]
    pub const fn body(&self) -> &'a [u8] {
        self.body
    }
}

/// Verification and recovery policy for a [`PacketReader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReaderOptions {
    /// Verify the header and secondary-header checksums (§11.2.1.1j,
    /// §11.2.1.2c).
    pub verify_header_checksums: bool,
    /// Verify the trailer data checksum (§11.2.1.4).
    pub verify_data_checksum: bool,
    /// On a parse error at a valid sync, scan forward for the next sync pattern
    /// and continue, rather than ending iteration.
    pub recover_on_error: bool,
}

impl Default for ReaderOptions {
    /// Strict and self-healing: verify all checksums and resynchronize on
    /// corruption.
    fn default() -> Self {
        ReaderOptions {
            verify_header_checksums: true,
            verify_data_checksum: true,
            recover_on_error: true,
        }
    }
}

/// An iterator over the Chapter 11 packets in a byte slice.
#[derive(Debug, Clone)]
pub struct PacketReader<'a> {
    data: &'a [u8],
    pos: usize,
    options: ReaderOptions,
    done: bool,
}

impl<'a> PacketReader<'a> {
    /// Create a reader over `data` using the default ([`ReaderOptions::default`])
    /// strict, self-healing policy.
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        Self::with_options(data, ReaderOptions::default())
    }

    /// Create a reader over `data` with explicit [`ReaderOptions`].
    #[must_use]
    pub fn with_options(data: &'a [u8], options: ReaderOptions) -> Self {
        PacketReader {
            data,
            pos: 0,
            options,
            done: false,
        }
    }

    /// Byte offset of the reader's cursor within the backing slice.
    #[must_use]
    pub const fn position(&self) -> usize {
        self.pos
    }

    /// Find the next sync pattern at or after `from`, returning its offset.
    fn find_sync(&self, from: usize) -> Option<usize> {
        let [lo, hi] = SYNC_PATTERN.to_le_bytes();
        let mut i = from;
        // Need two bytes for a sync, so the last candidate offset is len - 2.
        while i + 1 < self.data.len() {
            if self.data[i] == lo && self.data[i + 1] == hi {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    /// Parse a complete packet starting at `start`, returning it and the number
    /// of bytes it occupies. Performs only bounds-safe slicing.
    fn parse_at(&self, start: usize) -> Result<(RawPacket<'a>, usize)> {
        let buf = self.data.get(start..).ok_or(Irig106Error::Truncated {
            context: "packet start",
            needed: HEADER_LEN,
            available: 0,
        })?;
        let header = PacketHeader::parse_with(buf, self.options.verify_header_checksums)?;

        let packet_len = usize::try_from(header.packet_length).unwrap_or(usize::MAX);
        let packet = buf.get(0..packet_len).ok_or(Irig106Error::Truncated {
            context: "whole packet (packet length)",
            needed: packet_len,
            available: buf.len(),
        })?;

        let secondary_header = if header.flags.secondary_header_present() {
            let sec_buf = packet.get(HEADER_LEN..).ok_or(Irig106Error::Truncated {
                context: "packet secondary header",
                needed: HEADER_LEN + crate::secondary::SECONDARY_HEADER_LEN,
                available: packet.len(),
            })?;
            Some(SecondaryHeader::parse_with(
                sec_buf,
                header.flags.secondary_time_format(),
                self.options.verify_header_checksums,
            )?)
        } else {
            None
        };

        let body_offset = header.body_offset();
        let checksum_type = header.flags.checksum_type();
        let checksum_len = checksum_type.len_bytes();

        // The data checksum covers the body plus filler: everything from the
        // end of the header(s) up to the stored checksum (§11.2.1.4).
        let region_end = packet_len
            .checked_sub(checksum_len)
            .ok_or(Irig106Error::BadField {
                field: "packet length",
                value: header.packet_length.into(),
                reason: "shorter than its own data checksum",
            })?;
        if region_end < body_offset {
            return Err(Irig106Error::BadField {
                field: "packet length",
                value: header.packet_length.into(),
                reason: "too short for header(s) plus data checksum",
            });
        }
        let checksum_region =
            packet
                .get(body_offset..region_end)
                .ok_or(Irig106Error::Truncated {
                    context: "packet body region",
                    needed: region_end,
                    available: packet.len(),
                })?;
        if self.options.verify_data_checksum && checksum_type != crate::packet::ChecksumType::None {
            let trailer = packet.get(region_end..).ok_or(Irig106Error::Truncated {
                context: "data checksum",
                needed: packet_len,
                available: packet.len(),
            })?;
            verify_data_checksum(checksum_region, trailer, checksum_type)?;
        }

        // The exposed body is exactly the valid data length (§11.2.1.1d),
        // excluding filler and the data checksum.
        let data_len = usize::try_from(header.data_length).unwrap_or(usize::MAX);
        let body_end = body_offset
            .checked_add(data_len)
            .ok_or(Irig106Error::BadField {
                field: "data length",
                value: header.data_length.into(),
                reason: "overflows the packet body offset",
            })?;
        if body_end > region_end {
            return Err(Irig106Error::BadField {
                field: "data length",
                value: header.data_length.into(),
                reason: "extends past the packet body into the trailer",
            });
        }
        let body = packet
            .get(body_offset..body_end)
            .ok_or(Irig106Error::Truncated {
                context: "packet body (data length)",
                needed: body_end,
                available: packet.len(),
            })?;

        Ok((
            RawPacket {
                header,
                secondary_header,
                body,
            },
            packet_len,
        ))
    }

    /// Advance the cursor after an error: resynchronize past the current packet
    /// if recovery is enabled, otherwise stop the iterator.
    fn recover_or_stop(&mut self) {
        if self.options.recover_on_error {
            match self.find_sync(self.pos + 2) {
                Some(next) => self.pos = next,
                None => self.done = true,
            }
        } else {
            self.done = true;
        }
    }
}

impl<'a> Iterator for PacketReader<'a> {
    type Item = Result<RawPacket<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.done {
                return None;
            }
            // Need at least a sync pattern to continue.
            if self.pos + 2 > self.data.len() {
                self.done = true;
                return None;
            }
            let sync = u16::from_le_bytes([self.data[self.pos], self.data[self.pos + 1]]);
            if sync != SYNC_PATTERN {
                // Not at a packet boundary (leading garbage or mid-stream
                // corruption): silently seek to the next sync pattern.
                if let Some(next) = self.find_sync(self.pos + 1) {
                    self.pos = next;
                    continue;
                }
                self.done = true;
                return None;
            }

            return match self.parse_at(self.pos) {
                Ok((packet, consumed)) => {
                    // `consumed` is >= HEADER_LEN (validated), so the cursor
                    // always advances and iteration terminates.
                    self.pos += consumed;
                    Some(Ok(packet))
                }
                Err(err) => {
                    self.recover_or_stop();
                    Some(Err(err))
                }
            };
        }
    }
}
