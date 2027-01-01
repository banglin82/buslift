//! Per-source reassembly for many aircraft / recorders at once.

use std::collections::{BTreeMap, VecDeque};

use super::header::UdpTransferHeader;
use super::reassembler::StreamReassembler;
use crate::error::Result;

/// Identifies one logical datagram source: the network peer plus, for
/// Format 3 transfer headers that carry one, the source ID (§10.3.9.1.5).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceStreamId<K> {
    /// The sending peer (e.g. a socket address).
    pub peer: K,
    /// The Format 3 source ID, or `None` for Format 1/2 and for Format 3 with
    /// an empty source-ID field.
    pub src_id: Option<u16>,
}

/// Reassembles datagrams from many sources at once, keeping one isolated
/// [`StreamReassembler`] per [`SourceStreamId`] so that several aircraft
/// sharing the same Chapter 10 channel IDs (or one relay multiplexing many
/// recorders by Format 3 source ID) never corrupt each other's packets.
#[derive(Debug)]
pub struct MultiSourceReassembler<K> {
    reassemblers: BTreeMap<SourceStreamId<K>, StreamReassembler>,
    completed: VecDeque<(SourceStreamId<K>, Vec<u8>)>,
}

impl<K: Ord + Clone> Default for MultiSourceReassembler<K> {
    fn default() -> Self {
        Self {
            reassemblers: BTreeMap::new(),
            completed: VecDeque::new(),
        }
    }
}

impl<K: Ord + Clone> MultiSourceReassembler<K> {
    /// Create an empty multi-source reassembler.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Route one datagram from `peer` to its source's reassembler. Returns the
    /// derived [`SourceStreamId`] and the number of whole packets that became
    /// available.
    ///
    /// # Errors
    /// Same as [`StreamReassembler::push_datagram`].
    pub fn push_datagram(
        &mut self,
        peer: K,
        datagram: &[u8],
    ) -> Result<(SourceStreamId<K>, usize)> {
        let (header, _) = UdpTransferHeader::parse(datagram)?;
        let src_id = match header {
            UdpTransferHeader::Format3 {
                src_id_len, src_id, ..
            } if src_id_len > 0 => Some(src_id),
            _ => None,
        };
        let id = SourceStreamId { peer, src_id };
        let inner = self.reassemblers.entry(id.clone()).or_default();
        let count = inner.push_datagram(datagram)?;
        for packet in inner.drain() {
            self.completed.push_back((id.clone(), packet));
        }
        Ok((id, count))
    }

    /// Pop the next reassembled packet with its source.
    pub fn next_packet(&mut self) -> Option<(SourceStreamId<K>, Vec<u8>)> {
        self.completed.pop_front()
    }

    /// Drain all currently reassembled packets with their sources.
    pub fn drain(&mut self) -> impl Iterator<Item = (SourceStreamId<K>, Vec<u8>)> + '_ {
        self.completed.drain(..)
    }

    /// Number of distinct sources seen (and not removed).
    #[must_use]
    pub fn source_count(&self) -> usize {
        self.reassemblers.len()
    }

    /// The known sources, in sorted order.
    pub fn sources(&self) -> impl Iterator<Item = &SourceStreamId<K>> {
        self.reassemblers.keys()
    }

    /// Forget a source, returning its reassembler state.
    pub fn remove_source(&mut self, id: &SourceStreamId<K>) -> Option<StreamReassembler> {
        self.reassemblers.remove(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::{F3_HEADER_LEN, sample_packet};

    fn f1_segment(channel: u16, seq: u8, offset: usize, payload: &[u8], udp_seq: u32) -> Vec<u8> {
        let mut d = Vec::new();
        UdpTransferHeader::Format1Segmented {
            udp_seq,
            channel_id: channel,
            channel_seq: seq,
            segment_offset: u32::try_from(offset).unwrap(),
        }
        .encode(&mut d);
        d.extend_from_slice(payload);
        d
    }

    #[test]
    fn multi_source_separates_peers_sharing_a_channel_id() {
        let a = sample_packet(0x0220, 1, vec![0xA1; 64]);
        let b = sample_packet(0x0220, 1, vec![0xB2; 64]);
        let (ha, hb) = (a.len() / 2, b.len() / 2);
        let mut r = MultiSourceReassembler::new();
        r.push_datagram("tail-687", &f1_segment(0x0220, 3, 0, &a[..ha], 1))
            .unwrap();
        r.push_datagram("tail-688", &f1_segment(0x0220, 3, 0, &b[..hb], 1))
            .unwrap();
        let (id_a, n_a) = r
            .push_datagram("tail-687", &f1_segment(0x0220, 3, ha, &a[ha..], 2))
            .unwrap();
        let (id_b, n_b) = r
            .push_datagram("tail-688", &f1_segment(0x0220, 3, hb, &b[hb..], 2))
            .unwrap();
        assert_eq!((n_a, n_b), (1, 1));
        assert_eq!(id_a.peer, "tail-687");
        assert_eq!(id_a.src_id, None);
        assert_eq!(id_b.peer, "tail-688");
        assert_eq!(r.source_count(), 2);
        let got: Vec<_> = r.drain().collect();
        assert_eq!(got, vec![(id_a, a), (id_b, b)]);
    }

    #[test]
    fn multi_source_separates_format3_source_ids_from_one_relay() {
        let streams: [(u16, Vec<u8>, Vec<u8>); 2] = [
            (
                1,
                sample_packet(0x0220, 1, vec![1; 16]),
                sample_packet(0x0220, 2, vec![11; 16]),
            ),
            (
                2,
                sample_packet(0x0220, 1, vec![2; 16]),
                sample_packet(0x0220, 2, vec![22; 16]),
            ),
        ];
        let datagram = |src_id: u16, seq: u32, offset: u16, bytes: &[u8]| {
            let mut d = Vec::new();
            UdpTransferHeader::Format3 {
                src_id_len: 2,
                pkt_start_offset: offset,
                datagram_seq: seq,
                src_id,
            }
            .encode(&mut d);
            d.extend_from_slice(bytes);
            d
        };
        let header_len = u16::try_from(F3_HEADER_LEN).unwrap();
        let mut r = MultiSourceReassembler::new();
        // Each packet is split mid-stream and the two sources interleave.
        let cut = streams[0].1.len() / 2;
        for (src, first, _) in &streams {
            r.push_datagram("relay", &datagram(*src, 1, header_len, &first[..cut]))
                .unwrap();
        }
        for (src, first, _) in &streams {
            r.push_datagram("relay", &datagram(*src, 2, 0, &first[cut..]))
                .unwrap();
        }
        for (src, _, second) in &streams {
            r.push_datagram("relay", &datagram(*src, 3, header_len, second))
                .unwrap();
        }
        assert_eq!(r.source_count(), 2);
        let mut by_src: BTreeMap<Option<u16>, Vec<Vec<u8>>> = BTreeMap::new();
        for (id, packet) in r.drain() {
            assert_eq!(id.peer, "relay");
            by_src.entry(id.src_id).or_default().push(packet);
        }
        for (src, first, second) in streams {
            assert_eq!(by_src[&Some(src)], vec![first, second], "src_id {src}");
        }
    }

    #[test]
    fn multi_source_empty_format3_source_id_is_none() {
        let p = sample_packet(0x10, 1, vec![0; 8]);
        let mut d = Vec::new();
        UdpTransferHeader::Format3 {
            src_id_len: 0,
            pkt_start_offset: 8,
            datagram_seq: 1,
            src_id: 0,
        }
        .encode(&mut d);
        d.extend_from_slice(&p);
        let mut r = MultiSourceReassembler::new();
        let (id, n) = r.push_datagram(7u8, &d).unwrap();
        assert_eq!((id.src_id, n), (None, 1));
    }

    #[test]
    fn multi_source_remove_source_drops_state() {
        let p = sample_packet(0x10, 1, vec![0; 8]);
        let mut d = Vec::new();
        UdpTransferHeader::Format1Full { udp_seq: 1 }.encode(&mut d);
        d.extend_from_slice(&p);
        let mut r = MultiSourceReassembler::new();
        let (id, _) = r.push_datagram("a", &d).unwrap();
        r.push_datagram("b", &d).unwrap();
        assert_eq!(r.source_count(), 2);
        assert!(r.remove_source(&id).is_some());
        assert_eq!(r.source_count(), 1);
        assert_eq!(r.sources().next().unwrap().peer, "b");
        assert!(r.remove_source(&id).is_none());
        assert_eq!(r.next_packet().map(|(i, _)| i.peer), Some("a"));
    }
}
