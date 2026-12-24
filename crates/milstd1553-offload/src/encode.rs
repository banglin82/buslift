//! Payload encodings for [`NormalizedEvent`]: JSON, CBOR and Protocol Buffers.
//!
//! JSON is always available. CBOR needs the `cbor` feature and Protocol Buffers
//! the `protobuf` feature (both on by default); without its feature an encoding
//! still parses but returns [`SinkError::NotImplemented`]. The Protocol Buffers
//! schema is `docs/schema/normalized-event.proto`.

use std::fmt;
use std::str::FromStr;

use crate::record::NormalizedEvent;
use crate::sink::SinkError;

/// Wire format of an event payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PayloadEncoding {
    /// UTF-8 JSON, the same shape as the JSONL sink.
    #[default]
    Json,
    /// CBOR (RFC 8949) with the same field names as JSON.
    Cbor,
    /// Protocol Buffers message `buslift.v1.NormalizedEvent`.
    Protobuf,
}

impl PayloadEncoding {
    /// MIME type describing the payload.
    #[must_use]
    pub const fn content_type(&self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::Cbor => "application/cbor",
            Self::Protobuf => "application/x-protobuf",
        }
    }

    /// Serialize an event.
    ///
    /// # Errors
    /// [`SinkError::Serialize`] if serialization fails, or
    /// [`SinkError::NotImplemented`] if the encoding's feature is disabled.
    pub fn encode(&self, event: &NormalizedEvent) -> Result<Vec<u8>, SinkError> {
        match self {
            Self::Json => serde_json::to_vec(event).map_err(serialize_error),
            #[cfg(feature = "cbor")]
            Self::Cbor => {
                let mut out = Vec::new();
                ciborium::into_writer(event, &mut out).map_err(serialize_error)?;
                Ok(out)
            }
            #[cfg(not(feature = "cbor"))]
            Self::Cbor => Err(SinkError::NotImplemented("cbor feature disabled")),
            #[cfg(feature = "protobuf")]
            Self::Protobuf => Ok(crate::proto::encode(event)),
            #[cfg(not(feature = "protobuf"))]
            Self::Protobuf => Err(SinkError::NotImplemented("protobuf feature disabled")),
        }
    }

    /// Deserialize an event produced by [`PayloadEncoding::encode`].
    ///
    /// # Errors
    /// [`SinkError::Serialize`] if the bytes are not a valid event, or
    /// [`SinkError::NotImplemented`] if the encoding's feature is disabled.
    pub fn decode(&self, bytes: &[u8]) -> Result<NormalizedEvent, SinkError> {
        match self {
            Self::Json => serde_json::from_slice(bytes).map_err(serialize_error),
            #[cfg(feature = "cbor")]
            Self::Cbor => ciborium::from_reader(bytes).map_err(serialize_error),
            #[cfg(not(feature = "cbor"))]
            Self::Cbor => Err(SinkError::NotImplemented("cbor feature disabled")),
            #[cfg(feature = "protobuf")]
            Self::Protobuf => crate::proto::decode(bytes),
            #[cfg(not(feature = "protobuf"))]
            Self::Protobuf => Err(SinkError::NotImplemented("protobuf feature disabled")),
        }
    }
}

#[allow(clippy::needless_pass_by_value)]
fn serialize_error(e: impl fmt::Display) -> SinkError {
    SinkError::Serialize(e.to_string())
}

impl fmt::Display for PayloadEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Json => "json",
            Self::Cbor => "cbor",
            Self::Protobuf => "protobuf",
        })
    }
}

impl FromStr for PayloadEncoding {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "json" => Ok(Self::Json),
            "cbor" => Ok(Self::Cbor),
            "protobuf" | "proto" | "pb" => Ok(Self::Protobuf),
            other => Err(format!(
                "unknown encoding `{other}` (expected json, cbor or protobuf)"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [PayloadEncoding; 3] = [
        PayloadEncoding::Json,
        PayloadEncoding::Cbor,
        PayloadEncoding::Protobuf,
    ];

    #[test]
    fn parses_names_and_aliases() {
        for encoding in ALL {
            assert_eq!(encoding.to_string().parse(), Ok(encoding));
        }
        for alias in ["proto", "pb"] {
            assert_eq!(alias.parse(), Ok(PayloadEncoding::Protobuf));
        }
        assert!("xml".parse::<PayloadEncoding>().is_err());
        assert_eq!(PayloadEncoding::default(), PayloadEncoding::Json);
    }

    #[cfg(all(feature = "cbor", feature = "protobuf"))]
    #[test]
    fn every_encoding_round_trips_and_binary_ones_are_smaller() {
        for event in crate::testutil::sample_events() {
            let json_len = PayloadEncoding::Json.encode(&event).unwrap().len();
            for encoding in ALL {
                let bytes = encoding.encode(&event).unwrap();
                assert_eq!(encoding.decode(&bytes).unwrap(), event, "{encoding}");
                if encoding != PayloadEncoding::Json {
                    assert!(bytes.len() < json_len, "{encoding}: {}", bytes.len());
                }
            }
        }
    }

    #[test]
    fn garbage_is_rejected() {
        for encoding in ALL {
            assert!(encoding.decode(&[0xFF, 0x00, 0x13]).is_err(), "{encoding}");
        }
    }
}
