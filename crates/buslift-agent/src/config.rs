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
    /// Concurrent capture streams. When non-empty the top-level `[adapter]` is
    /// ignored and every entry runs in its own task with isolated state and
    /// output.
    #[serde(default)]
    pub streams: Vec<StreamConfig>,
}

/// `[agent]` section.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Human-readable agent name, recorded as the event source.
    pub name: String,
    /// When true (default), the agent refuses any non-passive operation.
    pub passive_only: bool,
    /// Aircraft / tail identifier stamped on events (default for `[[streams]]`
    /// entries that do not set their own).
    #[serde(default)]
    pub aircraft_id: Option<String>,
    /// Flight / sortie identifier stamped on events (default for
    /// `[[streams]]` entries that do not set their own).
    #[serde(default)]
    pub flight_id: Option<String>,
}

/// `[adapter]` section.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterConfig {
    /// Adapter type: `mock`, `replay` (JSONL), `ch10` (IRIG-106 Chapter 10
    /// recording), or `ch10-udp` (live Chapter 10 over UDP, demultiplexed per
    /// aircraft) — all passive.
    pub r#type: String,
    /// Bus channel label (`A`/`B`).
    pub channel: String,
    /// Path to the replay source when `type = "replay"` (JSONL) or
    /// `type = "ch10"` (a `.ch10` recording).
    #[serde(default)]
    pub path: Option<String>,
    /// UDP bind address for `type = "ch10-udp"`, e.g. `"0.0.0.0:5000"`.
    #[serde(default)]
    pub bind: Option<String>,
    /// Optional map from a Format 3 source ID (decimal string, e.g. `"1"`) or
    /// a peer IP / `ip:port` to an `aircraft_id`, for `ch10-udp`.
    #[serde(default)]
    pub src_id_map: std::collections::BTreeMap<String, String>,
    /// For `ch10-udp`: exit after this many milliseconds without a datagram
    /// (measured from start until the first one arrives). Unset runs until a
    /// shutdown signal.
    #[serde(default)]
    pub idle_timeout_ms: Option<u64>,
    /// For `ch10-udp`: start a new flight for an aircraft when a datagram
    /// arrives at least this many milliseconds after its previous one.
    #[serde(default)]
    pub flight_gap_ms: Option<u64>,
    /// For `ch10-udp`: start a new flight for an aircraft when a new TMATS
    /// packet arrives after the current flight has carried other traffic.
    #[serde(default = "default_true")]
    pub rotate_on_tmats: bool,
}

fn default_true() -> bool {
    true
}

/// One concurrently running capture stream (`[[streams]]`), typically one
/// aircraft.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamConfig {
    /// Stream name; recorded as the event source and used as the
    /// `aircraft_id` when none is given.
    pub name: String,
    /// Aircraft / tail identifier (defaults to `name`).
    #[serde(default)]
    pub aircraft_id: Option<String>,
    /// Flight / sortie identifier.
    #[serde(default)]
    pub flight_id: Option<String>,
    /// The stream's capture adapter (inline `type`, `channel`, `path`, ...).
    #[serde(flatten)]
    pub adapter: AdapterConfig,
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
    /// Sink kind: `jsonl`/`stdout`, `parquet`, `arrow` (IPC file),
    /// `arrow-stream` (IPC stream), or `ch10` (one Chapter 10 recording per
    /// flight). Other values are scaffolds in
    /// `milstd1553-offload` and fall back to jsonl/stdout.
    pub sink: String,
    /// When set, every flight is also archived as its own `.ch10` file in this
    /// directory, in parallel with the primary sink.
    #[serde(default)]
    pub ch10_archive_dir: Option<String>,
    /// Optional subject/topic/target for networked sinks.
    #[serde(default)]
    pub subject: Option<String>,
    /// Output file for the single-file sinks (`parquet`, `arrow`,
    /// `arrow-stream`). Required for `parquet`/`arrow` unless `split_by` is
    /// set; `arrow-stream` writes to stdout when unset.
    #[serde(default)]
    pub path: Option<String>,
    /// Batch size before flushing (rows per record batch for the columnar
    /// sinks).
    pub batch_size: usize,
    /// Flush interval in milliseconds.
    pub flush_interval_ms: u64,
    /// Break the capture into separate isolated output streams along this
    /// dimension: `bus`, `rt`, `subaddress`, or `message_type`. When unset
    /// (default), all events go to a single stream. Requires the `jsonl`/
    /// `stdout`, `parquet`, `arrow`, or `arrow-stream` sink; each stream is
    /// written to `<split_dir>/<key>.<jsonl|parquet|arrow|arrows>`.
    #[serde(default)]
    pub split_by: Option<String>,
    /// Directory for per-stream files when `split_by` is set
    /// (default: `./streams`).
    #[serde(default)]
    pub split_dir: Option<String>,
    /// Output directory layout: `hive` (`<split_dir>/aircraft_id=<id>/
    /// [flight_id=<id>/][<key>=<value>/]events.<ext>`) or `flat`
    /// (`<split_dir>/<key>.<ext>`). Defaults to `hive` for `[[streams]]` and
    /// `ch10-udp`, and `flat` otherwise.
    #[serde(default)]
    pub layout: Option<String>,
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
            aircraft_id: None,
            flight_id: None,
        }
    }
}

impl Default for AdapterConfig {
    fn default() -> Self {
        Self {
            r#type: "mock".to_string(),
            channel: "A".to_string(),
            path: None,
            bind: None,
            src_id_map: std::collections::BTreeMap::new(),
            idle_timeout_ms: None,
            flight_gap_ms: None,
            rotate_on_tmats: true,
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
            ch10_archive_dir: None,
            subject: None,
            path: None,
            batch_size: 100,
            flush_interval_ms: 500,
            split_by: None,
            split_dir: None,
            layout: None,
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
