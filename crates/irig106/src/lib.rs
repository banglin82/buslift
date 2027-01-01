//! # irig106
//!
//! Foundation for **IRIG 106 Chapter 11** ("Recorder Data Packet Format
//! Standard") packet framing. This crate implements the *common* packet
//! structure shared by every Chapter 11 data type:
//!
//! - the fixed 24-byte primary [`PacketHeader`] (sync `0xEB25`, channel ID,
//!   lengths, packet flags, data type, 48-bit RTC, header checksum —
//!   §11.2.1.1);
//! - the optional 12-byte [`SecondaryHeader`] time field (Chapter 4 / IEEE
//!   1588 / ERTC — §11.2.1.2);
//! - the packet trailer data checksum (8/16/32-bit — §11.2.1.4);
//! - generic [`Csdw`] channel-specific-data-word access (§11.2.1.3a);
//! - a [`TimeCorrelation`] mapping the relative time counter to absolute time
//!   (§11.2.1.1i);
//! - the bounds-safe, resynchronizing [`PacketReader`] iterator over a byte
//!   stream, yielding [`RawPacket`]s.
//!
//! On top of that framing it decodes the common per-data-type bodies via
//! [`parse_body`] into [`PacketBody`]: MIL-STD-1553 Format 1 ([`Ms1553Body`],
//! §11.2.4.2), MIL-STD-1553 Format 2 / 16PP194 ([`Ms1553Format2Body`],
//! §11.2.4.3), Time Format 1 ([`TimeBody`], §11.2.3.2), the
//! Computer-Generated Format 1 / TMATS setup record ([`TmatsBody`], §11.2.7.2),
//! and — when the `arinc429` feature is enabled (on by default) — ARINC 429
//! Format 0 ([`body::arinc429::Arinc429Body`], §11.2.8). Other data types fall
//! back to [`PacketBody::Unparsed`]. The Chapter 10 file/stream layer builds on
//! these types.
//!
//! ## Design contract
//! - Little-endian throughout (§11.2.1).
//! - No panics in library code: every parse path returns [`Irig106Error`];
//!   malformed input never indexes out of bounds or overflows.
//! - `#![forbid(unsafe_code)]`.
//!
//! Field-level behaviour cites the governing IRIG 106-23 Chapter 11
//! paragraph/figure in its documentation and tests; standard prose is
//! summarized, not reproduced.

#![forbid(unsafe_code)]

mod bytes;

pub mod body;
pub mod csdw;
pub mod error;
pub mod file;
pub mod index;
pub mod ms1553;
pub mod packet;
pub mod reader;
pub mod secondary;
pub mod stream;
pub mod time;
pub mod trailer;
pub mod writer;

#[cfg(feature = "arinc429")]
pub use body::arinc429::{Arinc429Body, Arinc429Message, BusSpeed};
pub use body::ms1553::{
    BlockStatusWord, Bus, GapTimesWord, Ms1553Body, Ms1553Message, TimeTagBits,
};
pub use body::ms1553_fmt2::{
    Ms1553Format2Body, Pp194BusId, Pp194StatusWord, Pp194Transaction, Pp194Word,
};
pub use body::time_pkt::{TimeBody, TimeFormat, TimeOfYear, TimeSource};
pub use body::tmats::{ChannelDataSource, TmatsBody};
pub use body::{IntraPacketHeader, PacketBody, parse_body};
pub use csdw::Csdw;
pub use error::{ChecksumKind, Irig106Error, Result};
pub use file::{Ch10File, Ch10Report, Ch10Writer, ChecksumPolicy, TimedMs1553Message};
pub use index::{
    NodeIndex, NodeIndexBody, NodeIndexEntry, RECORDING_INDEX, RecordingIndex, RootIndex,
    RootIndexBody, RootIndexEntry,
};
// The recording-layer 1553 reader/builder lives in the top-level [`ms1553`]
// module and is reached via its module path (`irig106::ms1553::…`). Its type
// names overlap with the body-parser types re-exported above
// (`Ms1553Body`/`Ms1553Message`/`BlockStatusWord`), so it is intentionally not
// re-exported at the crate root to keep both namespaces unambiguous.
pub use packet::{
    ChecksumType, HEADER_LEN, IptsSource, PacketFlags, PacketHeader, SYNC_PATTERN,
    SecondaryTimeFormat,
};
pub use reader::{PacketReader, RawPacket, ReaderOptions};
pub use secondary::{SECONDARY_HEADER_LEN, SecondaryHeader, SecondaryTime};
pub use stream::{MultiSourceReassembler, SourceStreamId, StreamReassembler, UdpTransferHeader};
pub use time::{AbsoluteTime, RTC_FREQUENCY_HZ, RTC_MAX, RTC_TICK_NANOS, TimeCorrelation};
pub use trailer::{DataChecksum, compute_data_checksum, verify_data_checksum};
pub use writer::PacketWriter;
