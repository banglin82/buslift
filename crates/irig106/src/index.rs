//! Recording index packets (Computer-Generated Data, Format 3, §11.2.7.4).
//!
//! A Chapter 10 recording with indexing enabled ends with a *root index*
//! packet (Figure 11-39/Table 11-32) whose entries point at *node index*
//! packets (Table 11-33/Figure 11-42) scattered through the file; node entries
//! in turn point at the data packets they describe. Index packets give direct,
//! random access into a recording without scanning every packet.
//!
//! The index mechanism is meaningful only for recorded files, not for streamed
//! Chapter 11 packets (§11.2.7.4). Because index packets are ordinary Chapter
//! 11 packets, a reader that does not understand them already skips them safely
//! by packet length; this module additionally *reads* and *builds* them.
//!
//! Index entries optionally carry an intra-packet data header (IPDH) whose
//! presence is fixed for an entire recording by CSDW bit 29 (§11.2.7.4b). When
//! present it is treated as an opaque 8-byte field.

use crate::body::data_type;
use crate::bytes::{le_u32, le_u64};
use crate::error::Result;

/// Data type of a recording index packet: Computer-Generated Data, Format 3
/// (§11.2.7.4, Table 11-4).
pub const RECORDING_INDEX: u8 = 0x03;

/// Size of an optional index IPDH field, in bytes (two long words, Table 11-32).
const IPDH_LEN: usize = 8;
/// Size of an intra-packet time stamp, in bytes (§11.2.7.4c).
const IPTS_LEN: usize = 8;
/// Size of an 8-byte file-size / offset field.
const OFFSET_LEN: usize = 8;
/// Size of the fixed part of a node index entry: channel/type long word plus
/// the 8-byte data-packet offset (Figure 11-42).
const NODE_ENTRY_FIXED_LEN: usize = 4 + OFFSET_LEN;

/// The Computer-Generated Format 3 channel-specific data word (Figure 11-40).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexCsdw {
    /// Index type (bit 31): `false` = root index, `true` = node index.
    pub is_node: bool,
    /// File-size-present flag (bit 30): an 8-byte file size precedes the
    /// entries.
    pub file_size_present: bool,
    /// IPDH-present flag (bit 29): each entry carries an 8-byte IPDH.
    pub ipdh_present: bool,
    /// Number of index entries in the packet (bits 15-0).
    pub entry_count: u16,
}

impl IndexCsdw {
    /// Parse the CSDW from the first four bytes of an index packet body.
    pub fn parse(body: &[u8]) -> Result<Self> {
        let word = le_u32(body, 0, "recording index CSDW")?;
        Ok(Self {
            is_node: word & (1 << 31) != 0,
            file_size_present: word & (1 << 30) != 0,
            ipdh_present: word & (1 << 29) != 0,
            entry_count: (word & 0xFFFF) as u16,
        })
    }

    /// Serialize the CSDW to its 32-bit little-endian word.
    #[must_use]
    pub const fn to_word(self) -> u32 {
        let mut word = self.entry_count as u32;
        if self.is_node {
            word |= 1 << 31;
        }
        if self.file_size_present {
            word |= 1 << 30;
        }
        if self.ipdh_present {
            word |= 1 << 29;
        }
        word
    }
}

/// One root-index entry: the time of, and byte offset to, a node index packet
/// (Table 11-32).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RootIndexEntry {
    /// Intra-packet time stamp correlated to the node index (§11.2.7.4c).
    pub timestamp: u64,
    /// Zero-based byte offset to the node index packet's sync pattern.
    pub node_offset: u64,
}

/// A parsed root index packet (Table 11-32). The final entry of a root index is
/// a self/previous reference held in [`RootIndex::root_offset`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootIndex {
    /// Optional file size at the time the packet was written (§11.2.7.4d).
    pub file_size: Option<u64>,
    /// Node index entries.
    pub nodes: Vec<RootIndexEntry>,
    /// Intra-packet time stamp of the trailing root reference.
    pub root_timestamp: u64,
    /// Byte offset to the previous root index in the chain, or to this packet
    /// itself if it is the first/only root index (§11.2.7.4e).
    pub root_offset: u64,
}

/// One node-index entry: the location and identity of a data packet
/// (Figure 11-42).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeIndexEntry {
    /// Intra-packet time stamp correlated to the data packet (§11.2.7.4c).
    pub timestamp: u64,
    /// Channel ID of the indexed data packet.
    pub channel_id: u16,
    /// Data type of the indexed data packet (§11.2.1.1h).
    pub data_type: u8,
    /// Zero-based byte offset to the data packet's sync pattern.
    pub data_offset: u64,
}

/// A parsed node index packet (Table 11-33).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeIndex {
    /// Optional file size at the time the packet was written (§11.2.7.4f).
    pub file_size: Option<u64>,
    /// Node index entries.
    pub entries: Vec<NodeIndexEntry>,
}

/// A parsed recording index packet body (§11.2.7.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingIndex {
    /// A root index packet (Table 11-32).
    Root(RootIndex),
    /// A node index packet (Table 11-33).
    Node(NodeIndex),
}

impl RecordingIndex {
    /// Parse a recording index packet body (CSDW + entries). Returns
    /// [`crate::Irig106Error::Truncated`] if the body ends mid-entry. Never
    /// panics.
    pub fn parse(body: &[u8]) -> Result<Self> {
        let csdw = IndexCsdw::parse(body)?;
        let mut pos = 4;
        let file_size = if csdw.file_size_present {
            let fs = le_u64(body, pos, "recording index file size")?;
            pos += OFFSET_LEN;
            Some(fs)
        } else {
            None
        };
        let entry_count = usize::from(csdw.entry_count);

        if csdw.is_node {
            let mut entries = Vec::with_capacity(entry_count);
            for _ in 0..entry_count {
                let timestamp = le_u64(body, pos, "node index IPTS")?;
                pos += IPTS_LEN;
                if csdw.ipdh_present {
                    pos += IPDH_LEN;
                }
                let id_word = le_u32(body, pos, "node index id word")?;
                let offset = le_u64(body, pos + 4, "node index data offset")?;
                pos += NODE_ENTRY_FIXED_LEN;
                entries.push(NodeIndexEntry {
                    timestamp,
                    channel_id: (id_word & 0xFFFF) as u16,
                    data_type: ((id_word >> 16) & 0xFF) as u8,
                    data_offset: offset,
                });
            }
            Ok(RecordingIndex::Node(NodeIndex { file_size, entries }))
        } else {
            let mut nodes = Vec::with_capacity(entry_count);
            for _ in 0..entry_count {
                let timestamp = le_u64(body, pos, "root index IPTS")?;
                pos += IPTS_LEN;
                if csdw.ipdh_present {
                    pos += IPDH_LEN;
                }
                let node_offset = le_u64(body, pos, "root index node offset")?;
                pos += OFFSET_LEN;
                nodes.push(RootIndexEntry {
                    timestamp,
                    node_offset,
                });
            }
            // Trailing root self/previous reference (Table 11-32).
            let root_timestamp = le_u64(body, pos, "root index self IPTS")?;
            pos += IPTS_LEN;
            if csdw.ipdh_present {
                pos += IPDH_LEN;
            }
            let root_offset = le_u64(body, pos, "root index self offset")?;
            Ok(RecordingIndex::Root(RootIndex {
                file_size,
                nodes,
                root_timestamp,
                root_offset,
            }))
        }
    }
}

/// Builds a node index packet body (Table 11-33) for the writer. Produces the
/// exact bytes [`RecordingIndex::parse`] reads back, with no IPDH (the common
/// case) and no file size.
#[derive(Debug, Clone, Default)]
pub struct NodeIndexBody {
    file_size: Option<u64>,
    entries: Vec<NodeIndexEntry>,
}

impl NodeIndexBody {
    /// Begin an empty node index body.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record the file size at index-creation time (§11.2.7.4f).
    #[must_use]
    pub fn with_file_size(mut self, file_size: u64) -> Self {
        self.file_size = Some(file_size);
        self
    }

    /// Append a node index entry.
    #[must_use]
    pub fn push(mut self, entry: NodeIndexEntry) -> Self {
        self.entries.push(entry);
        self
    }

    /// Number of entries queued.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no entries are queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Serialize to a packet body (CSDW + optional file size + entries).
    #[must_use]
    pub fn to_body(&self) -> Vec<u8> {
        let csdw = IndexCsdw {
            is_node: true,
            file_size_present: self.file_size.is_some(),
            ipdh_present: false,
            entry_count: u16::try_from(self.entries.len()).unwrap_or(u16::MAX),
        };
        let mut out = Vec::new();
        out.extend_from_slice(&csdw.to_word().to_le_bytes());
        if let Some(fs) = self.file_size {
            out.extend_from_slice(&fs.to_le_bytes());
        }
        for entry in &self.entries {
            out.extend_from_slice(&entry.timestamp.to_le_bytes());
            let id_word = u32::from(entry.channel_id) | (u32::from(entry.data_type) << 16);
            out.extend_from_slice(&id_word.to_le_bytes());
            out.extend_from_slice(&entry.data_offset.to_le_bytes());
        }
        out
    }
}

/// Builds a root index packet body (Table 11-32) for the writer. No IPDH, no
/// file size by default.
#[derive(Debug, Clone, Default)]
pub struct RootIndexBody {
    file_size: Option<u64>,
    nodes: Vec<RootIndexEntry>,
    root_timestamp: u64,
    root_offset: u64,
}

impl RootIndexBody {
    /// Begin an empty root index body.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record the file size at index-creation time (§11.2.7.4d).
    #[must_use]
    pub fn with_file_size(mut self, file_size: u64) -> Self {
        self.file_size = Some(file_size);
        self
    }

    /// Set the trailing root self/previous reference (§11.2.7.4e).
    #[must_use]
    pub fn with_root_reference(mut self, timestamp: u64, root_offset: u64) -> Self {
        self.root_timestamp = timestamp;
        self.root_offset = root_offset;
        self
    }

    /// Append a node index reference.
    #[must_use]
    pub fn push(mut self, entry: RootIndexEntry) -> Self {
        self.nodes.push(entry);
        self
    }

    /// Serialize to a packet body (CSDW + optional file size + node entries +
    /// trailing root reference).
    #[must_use]
    pub fn to_body(&self) -> Vec<u8> {
        let csdw = IndexCsdw {
            is_node: false,
            file_size_present: self.file_size.is_some(),
            ipdh_present: false,
            entry_count: u16::try_from(self.nodes.len()).unwrap_or(u16::MAX),
        };
        let mut out = Vec::new();
        out.extend_from_slice(&csdw.to_word().to_le_bytes());
        if let Some(fs) = self.file_size {
            out.extend_from_slice(&fs.to_le_bytes());
        }
        for entry in &self.nodes {
            out.extend_from_slice(&entry.timestamp.to_le_bytes());
            out.extend_from_slice(&entry.node_offset.to_le_bytes());
        }
        out.extend_from_slice(&self.root_timestamp.to_le_bytes());
        out.extend_from_slice(&self.root_offset.to_le_bytes());
        out
    }
}

/// Compose the node-index id long word from a channel ID and data type
/// (Figure 11-42): channel ID in bits 15-0, data type in bits 23-16.
#[must_use]
pub const fn node_id_word(channel_id: u16, data_type: u8) -> u32 {
    (channel_id as u32) | ((data_type as u32) << 16)
}

/// Whether a data type identifies a recording index packet.
#[must_use]
pub const fn is_recording_index(dt: u8) -> bool {
    dt == RECORDING_INDEX
}

/// Re-export for callers matching on the well-known TMATS-first data type.
#[must_use]
pub const fn is_setup_record(dt: u8) -> bool {
    dt == data_type::COMPUTER_GENERATED_FORMAT_1_TMATS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Irig106Error;

    #[test]
    fn csdw_round_trips() {
        let csdw = IndexCsdw {
            is_node: true,
            file_size_present: true,
            ipdh_present: false,
            entry_count: 0x1234,
        };
        assert_eq!(
            IndexCsdw::parse(&csdw.to_word().to_le_bytes()).unwrap(),
            csdw
        );
    }

    #[test]
    fn node_index_round_trips() {
        let body = NodeIndexBody::new()
            .with_file_size(4096)
            .push(NodeIndexEntry {
                timestamp: 1000,
                channel_id: 0x20,
                data_type: data_type::MIL_STD_1553_FORMAT_1,
                data_offset: 512,
            })
            .push(NodeIndexEntry {
                timestamp: 2000,
                channel_id: 0x21,
                data_type: data_type::TIME_FORMAT_1,
                data_offset: 1024,
            })
            .to_body();

        let RecordingIndex::Node(node) = RecordingIndex::parse(&body).unwrap() else {
            panic!("expected node index");
        };
        assert_eq!(node.file_size, Some(4096));
        assert_eq!(node.entries.len(), 2);
        assert_eq!(node.entries[0].channel_id, 0x20);
        assert_eq!(node.entries[0].data_offset, 512);
        assert_eq!(node.entries[1].data_type, data_type::TIME_FORMAT_1);
    }

    #[test]
    fn root_index_round_trips() {
        let body = RootIndexBody::new()
            .push(RootIndexEntry {
                timestamp: 100,
                node_offset: 2048,
            })
            .push(RootIndexEntry {
                timestamp: 200,
                node_offset: 8192,
            })
            .with_root_reference(300, 0)
            .to_body();

        let RecordingIndex::Root(root) = RecordingIndex::parse(&body).unwrap() else {
            panic!("expected root index");
        };
        assert_eq!(root.file_size, None);
        assert_eq!(root.nodes.len(), 2);
        assert_eq!(root.nodes[1].node_offset, 8192);
        assert_eq!(root.root_timestamp, 300);
        assert_eq!(root.root_offset, 0);
    }

    #[test]
    fn truncated_index_body_is_reported() {
        // CSDW says one node entry but no entry bytes follow.
        let csdw = IndexCsdw {
            is_node: true,
            file_size_present: false,
            ipdh_present: false,
            entry_count: 1,
        };
        assert!(matches!(
            RecordingIndex::parse(&csdw.to_word().to_le_bytes()),
            Err(Irig106Error::Truncated { .. })
        ));
    }

    #[test]
    fn helpers_classify_data_types() {
        assert!(is_recording_index(RECORDING_INDEX));
        assert!(!is_recording_index(data_type::TIME_FORMAT_1));
        assert!(is_setup_record(
            data_type::COMPUTER_GENERATED_FORMAT_1_TMATS
        ));
        assert_eq!(node_id_word(0x20, 0x19), 0x0019_0020);
    }
}
