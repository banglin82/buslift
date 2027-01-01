//! Chapter 10 UDP streaming transport (§10.3.9): UDP transfer headers and
//! datagram reassembly back into Chapter 11 packets.
//!
//! A recorder streams Chapter 11 packets over UDP by prefixing each datagram
//! (or each packet/segment within it) with a *UDP transfer header*. Three
//! header formats are defined (§10.3.9.1.2–.6, Figures 10-2..10-8):
//!
//! - **Format 1** — little-endian; a non-segmented header (one or more whole
//!   Chapter 11 packets follow, Figure 10-2/10-4) or a segmented header (one
//!   packet split across datagrams, Figure 10-3/10-5).
//! - **Format 2** — one transfer header per whole-or-partial packet, allowing a
//!   datagram to pack several units (Figure 10-6/10-7).
//! - **Format 3** — a compact 8-byte header with a source ID and an offset to
//!   the first packet start; the packet stream is packed across datagrams
//!   (Figure 10-8).
//!
//! This module parses/encodes the transfer headers and reassembles datagrams
//! into whole Chapter 11 packets, operating purely on byte buffers so it is
//! testable without a socket. The concrete bit layouts follow the reference
//! `irig106lib` `i106_data_stream.h` structures, which are little-endian; the
//! standard describes Format 2 as network byte order, a known discrepancy noted
//! where it applies.

mod header;
mod multi;
mod reassembler;

pub use header::{
    F1_FULL_HEADER_LEN, F1_SEGMENTED_HEADER_LEN, F2_HEADER_LEN, F3_HEADER_LEN, UdpTransferHeader,
    format,
};
pub use multi::{MultiSourceReassembler, SourceStreamId};
pub use reassembler::StreamReassembler;

#[cfg(test)]
fn sample_packet(channel: u16, rtc: u64, body: Vec<u8>) -> Vec<u8> {
    use crate::packet::ChecksumType;
    use crate::writer::PacketWriter;

    PacketWriter::new(channel, 0x19, rtc, body)
        .with_checksum(ChecksumType::Sixteen)
        .to_vec()
}
