//! Agent configuration (TOML), mirroring the documented config layout.

use serde::{Deserialize, Serialize};

/// Top-level agent configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    /// Agent identity and safety settings.
    #[serde(default)]
    pub agent: AgentConfig,
    /// Capture adapter settings.
    #[serde(default)]
    pub adapter: AdapterConfig,
    /// Decode/validate settings.
    #[serde(default)]
    pub decode: DecodeConfig,
    /// Offload sink settings.
    #[serde(default)]
    pub offload: OffloadConfig,
    /// Observability settings.
    #[serde(default)]
    pub observability: ObservabilityConfig,
}

/// `[agent]` section.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Human-readable agent name, recorded as the event source.
    pub name: String,
    /// When true (default), the agent refuses any non-passive operation.
    pub passive_only: bool,
}

/// `[adapter]` section.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterConfig {
    /// Adapter type: `mock`, `replay` (JSONL), or `ch10` (IRIG-106 Chapter 10
    /// recording) — all passive.
    pub r#type: String,
    /// Bus channel label (`A`/`B`).
    pub channel: String,
    /// Path to the replay source when `type = "replay"` (JSONL) or
    /// `type = "ch10"` (a `.ch10` recording).
    #[serde(default)]
    pub path: Option<String>,
}

/// `[decode]` section.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecodeConfig {
    /// Run validators on every reconstructed message.
    pub validate: bool,
    /// Preserve raw words even when decoding/validation fails.
    pub preserve_invalid: bool,
}

/// `[offload]` section.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OffloadConfig {
    /// Sink kind: `jsonl`/`stdout`, `ch10` or `nats`. Anything else falls back
    /// to JSONL on stdout.
    pub sink: String,
    /// NATS subject (default `mil1553.raw`).
    #[serde(default)]
    pub subject: Option<String>,
    /// NATS server URL (default `nats://127.0.0.1:4222`).
    #[serde(default)]
    pub nats_url: Option<String>,
    /// NATS payload encoding: `json` (default), `cbor` or `protobuf`.
    #[serde(default)]
    pub encoding: Option<String>,
    /// Recording written when `sink = "ch10"`.
    #[serde(default)]
    pub ch10_path: Option<String>,
    /// Also archive every event to this `.ch10` recording, whatever the sink.
    #[serde(default)]
    pub ch10_archive_path: Option<String>,
    /// Batch size before flushing. Ignored by the `nats` sink, which has its
    /// own queue, and never applied to the Chapter 10 archive.
    pub batch_size: usize,
    /// Flush interval in milliseconds.
    pub flush_interval_ms: u64,
    /// Break the capture into separate isolated output streams along this
    /// dimension: `bus`, `rt`, `subaddress`, or `message_type`. When unset
    /// (default), all events go to a single stream. With the `jsonl`/`stdout`
    /// sink each stream is written to `<split_dir>/<key>.jsonl`; with `nats`
    /// it is published to `<subject>.<key>`.
    #[serde(default)]
    pub split_by: Option<String>,
    /// Directory for per-stream JSONL files when `split_by` is set
    /// (default: `./streams`).
    #[serde(default)]
    pub split_dir: Option<String>,
}

/// `[observability]` section.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservabilityConfig {
    /// Log format: `json` or `text`.
    pub log_format: String,
    /// Prometheus metrics bind address (scaffold).
    #[serde(default)]
    pub metrics_addr: Option<String>,
    /// OpenTelemetry OTLP endpoint (scaffold).
    #[serde(default)]
    pub otel_endpoint: Option<String>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            name: "buslift-agent".to_string(),
            passive_only: true,
        }
    }
}

impl Default for AdapterConfig {
    fn default() -> Self {
        Self {
            r#type: "mock".to_string(),
            channel: "A".to_string(),
            path: None,
        }
    }
}

impl Default for DecodeConfig {
    fn default() -> Self {
        Self {
            validate: true,
            preserve_invalid: true,
        }
    }
}

impl Default for OffloadConfig {
    fn default() -> Self {
        Self {
            sink: "jsonl".to_string(),
            subject: None,
            nats_url: None,
            encoding: None,
            ch10_path: None,
            ch10_archive_path: None,
            batch_size: 100,
            flush_interval_ms: 500,
            split_by: None,
            split_dir: None,
        }
    }
}

impl Default for ObservabilityConfig {
    fn default() -> Self {
        Self {
            log_format: "json".to_string(),
            metrics_addr: None,
            otel_endpoint: None,
        }
    }
}

impl Config {
    /// Parse a [`Config`] from a TOML string.
    ///
    /// # Errors
    /// Returns an error if the TOML is malformed.
    pub fn from_toml(s: &str) -> anyhow::Result<Self> {
        Ok(toml::from_str(s)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nats_and_archive_settings() {
        let config = Config::from_toml(
            "[offload]\nsink = \"nats\"\nnats_url = \"nats://broker:4222\"\n\
             subject = \"mil1553.raw\"\nencoding = \"protobuf\"\n\
             ch10_archive_path = \"capture.ch10\"\nbatch_size = 1\nflush_interval_ms = 250\n",
        )
        .unwrap();
        let offload = config.offload;
        assert_eq!(offload.sink, "nats");
        assert_eq!(offload.nats_url.as_deref(), Some("nats://broker:4222"));
        assert_eq!(offload.encoding.as_deref(), Some("protobuf"));
        assert_eq!(offload.ch10_archive_path.as_deref(), Some("capture.ch10"));
        assert_eq!(offload.ch10_path, None);
    }

    #[test]
    fn older_offload_sections_still_parse() {
        let config = Config::from_toml(
            "[offload]\nsink = \"jsonl\"\nbatch_size = 100\nflush_interval_ms = 500\n",
        )
        .unwrap();
        assert!(config.offload.nats_url.is_none() && config.offload.encoding.is_none());
    }
}
