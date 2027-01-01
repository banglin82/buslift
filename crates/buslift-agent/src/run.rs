//! The passive capture/decode/validate/offload loop with graceful shutdown.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_io::{BusAdapter, BusCapture, Ch10ReplayAdapter, FileReplayAdapter, MockAdapter};
use milstd1553_offload::{NormalizedEvent, Sink, StreamKey, TeeSink, sanitize_partition_value};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::config::{AdapterConfig, Config, DecodeConfig, OffloadConfig};
use crate::flight::{flight_id_for_seq, utc_flight_id_now};
use crate::metrics::Metrics;
use crate::output::{
    BoxedSink, Layout, SinkKind, ch10_flight_path, create_file, open_sink, single_file_path,
    with_batching,
};
use crate::udp::run_udp;

/// A capture source the agent can also close on exit.
pub(crate) trait Source: BusAdapter + BusCapture + Send {}

impl<T: BusAdapter + BusCapture + Send> Source for T {}

/// Build the capture source described by the config. Both supported adapters
/// are passive (read-only).
pub(crate) fn open_source(cfg: &AdapterConfig) -> anyhow::Result<Box<dyn Source>> {
    match cfg.r#type.as_str() {
        "replay" => {
            let path = cfg
                .path
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("adapter.path is required for type = \"replay\""))?;
            let text = std::fs::read_to_string(path)?;
            let mut adapter = FileReplayAdapter::from_jsonl(path, &text)?;
            adapter.open()?;
            Ok(Box::new(adapter))
        }
        "ch10" => {
            let path = cfg
                .path
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("adapter.path is required for type = \"ch10\""))?;
            let mut adapter = Ch10ReplayAdapter::from_path(path, path)?;
            adapter.open()?;
            Ok(Box::new(adapter))
        }
        "mock" => {
            // An empty mock adapter: the daemon idles until shutdown. Real
            // deployments point `type` at a hardware adapter (see
            // milstd1553-io::PlaceholderAdapter).
            let mut adapter = MockAdapter::new("mock", []);
            adapter.open()?;
            Ok(Box::new(adapter))
        }
        other => {
            anyhow::bail!(
                "unsupported adapter type `{other}` (passive adapters: mock, replay, ch10, ch10-udp)"
            )
        }
    }
}

/// The flight id stamped on events and the primary sink, or `None` when no
/// flight identity is configured or needed (keeping legacy paths unchanged).
pub(crate) fn primary_flight_id(stream: &StreamRun, start_utc: &str, seq: u32) -> Option<String> {
    let needed = stream.flight_id.is_some()
        || SinkKind::parse(&stream.offload.sink) == SinkKind::Ch10
        || stream.offload.ch10_archive_dir.is_some()
        || seq >= 2;
    needed.then(|| flight_id_for_seq(stream.flight_id.as_deref(), start_utc, seq))
}

/// Everything one capture stream needs, owned so it can run in its own task.
#[derive(Debug, Clone)]
pub(crate) struct StreamRun {
    /// Name used in logs.
    pub(crate) name: String,
    /// Event `source`.
    pub(crate) source_name: String,
    pub(crate) adapter: AdapterConfig,
    pub(crate) decode: DecodeConfig,
    pub(crate) offload: OffloadConfig,
    /// Aircraft identifier stamped on events and used as a partition.
    pub(crate) aircraft_id: Option<String>,
    /// Explicit aircraft identifier used for unmapped `ch10-udp` sources.
    pub(crate) fallback_aircraft_id: Option<String>,
    pub(crate) flight_id: Option<String>,
    pub(crate) hive: bool,
    /// Whether flat output is separated per aircraft.
    pub(crate) flat_stem: bool,
}

impl StreamRun {
    pub(crate) fn layout_for(&self, aircraft: Option<&str>, flight: Option<&str>) -> Layout {
        if self.hive {
            let mut prefix = Vec::new();
            if let Some(a) = aircraft {
                prefix.push(("aircraft_id", a.to_string()));
            }
            if let Some(f) = flight {
                prefix.push(("flight_id", f.to_string()));
            }
            Layout::Hive { prefix }
        } else {
            Layout::Flat {
                stem: if self.flat_stem {
                    aircraft.map(str::to_string)
                } else {
                    None
                },
                flight: flight.map(str::to_string),
            }
        }
    }
}

/// Resolve the stream set from the config: the legacy single adapter, or one
/// [`StreamRun`] per `[[streams]]` entry.
pub(crate) fn plan_streams(config: &Config) -> anyhow::Result<Vec<StreamRun>> {
    let multi = !config.streams.is_empty();
    let udp_top = config.adapter.r#type == "ch10-udp";
    let hive = match config.offload.layout.as_deref() {
        Some("hive") => true,
        Some("flat") => false,
        None => {
            multi
                || udp_top
                || config
                    .streams
                    .iter()
                    .any(|s| s.adapter.r#type == "ch10-udp")
        }
        Some(other) => {
            anyhow::bail!("offload.layout: unknown layout `{other}` (expected `hive` or `flat`)")
        }
    };
    if !multi {
        return Ok(vec![StreamRun {
            name: config.agent.name.clone(),
            source_name: config.agent.name.clone(),
            adapter: config.adapter.clone(),
            decode: config.decode.clone(),
            offload: config.offload.clone(),
            aircraft_id: config.agent.aircraft_id.clone(),
            fallback_aircraft_id: config.agent.aircraft_id.clone(),
            flight_id: config.agent.flight_id.clone(),
            hive,
            flat_stem: udp_top,
        }]);
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut runs = Vec::with_capacity(config.streams.len());
    for stream in &config.streams {
        let explicit = stream
            .aircraft_id
            .clone()
            .or_else(|| config.agent.aircraft_id.clone());
        let aircraft = explicit.clone().unwrap_or_else(|| stream.name.clone());
        let is_udp = stream.adapter.r#type == "ch10-udp";
        if !is_udp
            && !seen.insert((
                sanitize_partition_value(&aircraft),
                stream
                    .flight_id
                    .clone()
                    .or_else(|| config.agent.flight_id.clone())
                    .map(|f| sanitize_partition_value(&f)),
            ))
        {
            anyhow::bail!(
                "streams: `{}` would write to the same output as another stream \
                 (give each stream a distinct name/aircraft_id/flight_id)",
                stream.name
            );
        }
        runs.push(StreamRun {
            name: stream.name.clone(),
            source_name: stream.name.clone(),
            adapter: stream.adapter.clone(),
            decode: config.decode.clone(),
            offload: config.offload.clone(),
            aircraft_id: Some(aircraft),
            fallback_aircraft_id: explicit,
            flight_id: stream
                .flight_id
                .clone()
                .or_else(|| config.agent.flight_id.clone()),
            hive,
            flat_stem: true,
        });
    }
    Ok(runs)
}

/// Check the whole configuration without opening any source or sink, and
/// return the planned streams. Does not require input files to exist, so it
/// works offline (`buslift-agent --check`).
///
/// # Errors
/// Returns an error for an unknown layout/adapter/`split_by`, a sink this
/// build lacks, a missing required setting, or colliding stream outputs.
pub fn validate_config(config: &Config) -> anyhow::Result<Vec<StreamRun>> {
    let runs = plan_streams(config)?;
    let kind = SinkKind::parse(&config.offload.sink);
    kind.ensure_available()?;
    let split_by = match config.offload.split_by.as_deref() {
        Some(s) => {
            s.parse::<StreamKey>()
                .map_err(|e: String| anyhow::anyhow!("offload.split_by: {e}"))?;
            true
        }
        None => false,
    };
    for run in &runs {
        let adapter = &run.adapter;
        match adapter.r#type.as_str() {
            "replay" | "ch10" if adapter.path.is_none() => anyhow::bail!(
                "stream `{}`: adapter.path is required for type = \"{}\"",
                run.name,
                adapter.r#type
            ),
            "ch10-udp" if adapter.bind.is_none() => anyhow::bail!(
                "stream `{}`: adapter.bind is required for type = \"ch10-udp\"",
                run.name
            ),
            "mock" | "replay" | "ch10" | "ch10-udp" => {}
            other => anyhow::bail!(
                "stream `{}`: unsupported adapter type `{other}` \
                 (passive adapters: mock, replay, ch10, ch10-udp)",
                run.name
            ),
        }
        if adapter.r#type != "ch10-udp" && !split_by && config.offload.path.is_none() {
            let flight = primary_flight_id(run, "start", 1);
            let layout = run.layout_for(run.aircraft_id.as_deref(), flight.as_deref());
            let needs_path = matches!(kind, SinkKind::Parquet | SinkKind::Arrow | SinkKind::Ch10);
            if needs_path && single_file_path(Path::new("."), &layout, kind).is_none() {
                anyhow::bail!(
                    "offload.path (or offload.split_by) is required for sink = \"{}\"",
                    config.offload.sink
                );
            }
        }
    }
    Ok(runs)
}

/// Run the agent until the capture source is exhausted or `shutdown` is set.
///
/// With `[[streams]]` configured, every stream runs concurrently in its own
/// task with an isolated source, bus monitor and sink.
///
/// # Errors
/// Returns an error if a source cannot be opened or offload fails fatally.
pub async fn run(
    config: Config,
    metrics: Arc<Metrics>,
    shutdown: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    if !config.agent.passive_only {
        tracing::warn!(
            "passive_only is disabled in config; buslift-agent still only \
             supports passive capture and will not transmit"
        );
    }
    if !SinkKind::is_known_sink(&config.offload.sink) {
        tracing::warn!(
            sink = %config.offload.sink,
            "configured sink is a scaffold; falling back to jsonl/stdout"
        );
    }

    let mut runs = validate_config(&config)?;
    if runs.len() == 1 && config.streams.is_empty() {
        let single = runs.remove(0);
        return run_stream(single, metrics, shutdown).await;
    }

    let mut tasks = JoinSet::new();
    for stream in runs {
        tasks.spawn(run_stream(stream, metrics.clone(), shutdown.clone()));
    }
    let mut first_error = None;
    while let Some(joined) = tasks.join_next().await {
        let result = joined.unwrap_or_else(|e| Err(anyhow::anyhow!("stream task failed: {e}")));
        if let Err(e) = result {
            tracing::error!(error = %e, "stream failed; stopping the remaining streams");
            shutdown.store(true, Ordering::Relaxed);
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(()), Err)
}

pub(crate) async fn run_stream(
    stream: StreamRun,
    metrics: Arc<Metrics>,
    shutdown: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    let result = if stream.adapter.r#type == "ch10-udp" {
        run_udp(&stream, &metrics, &shutdown).await
    } else {
        run_adapter(&stream, &metrics, &shutdown).await
    };
    result.map_err(|e| anyhow::anyhow!("stream `{}`: {e:#}", stream.name))
}

/// Identity stamped on every event of a stream.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EventMeta<'a> {
    pub(crate) source: &'a str,
    pub(crate) aircraft_id: Option<&'a str>,
    pub(crate) flight_id: Option<&'a str>,
}

/// Replay/mock adapter loop for one stream.
pub(crate) async fn run_adapter(
    stream: &StreamRun,
    metrics: &Metrics,
    shutdown: &AtomicBool,
) -> anyhow::Result<()> {
    let mut source = open_source(&stream.adapter)?;
    let mut bm = BusMonitor::new();
    let start_utc = utc_flight_id_now();
    let flight = primary_flight_id(stream, &start_utc, 1);
    let layout = stream.layout_for(stream.aircraft_id.as_deref(), flight.as_deref());
    let primary = with_batching(open_sink(&stream.offload, &layout)?, &stream.offload);
    let mut sink: BoxedSink = if let Some(dir) = &stream.offload.ch10_archive_dir {
        let archive_flight = flight_id_for_seq(stream.flight_id.as_deref(), &start_utc, 1);
        let aircraft = stream.aircraft_id.as_deref().unwrap_or(&stream.name);
        let path = ch10_flight_path(Path::new(dir), stream.hive, Some(aircraft), &archive_flight);
        let archive = milstd1553_offload::Ch10Sink::new(create_file(&path)?);
        Box::new(TeeSink::new(primary, archive))
    } else {
        primary
    };
    let preserve_invalid = stream.decode.preserve_invalid;
    let flush_interval = Duration::from_millis(stream.offload.flush_interval_ms);
    let mut last_flush = Instant::now();
    let meta = EventMeta {
        source: &stream.source_name,
        aircraft_id: stream.aircraft_id.as_deref(),
        flight_id: flight.as_deref(),
    };

    tracing::info!(agent = %stream.name, "agent started (passive capture)");

    while !shutdown.load(Ordering::Relaxed) {
        match source.next_word() {
            Ok(Some(word)) => {
                metrics.words.fetch_add(1, Ordering::Relaxed);
                for ev in bm.push(word) {
                    handle_event(&meta, ev, preserve_invalid, metrics, sink.as_mut())?;
                }
            }
            Ok(None) => {
                // No word currently available; sleep briefly so an idle bus
                // does not busy-spin, and remain responsive to shutdown.
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Err(milstd1553_io::AdapterError::Exhausted) => {
                tracing::info!(agent = %stream.name, "capture source exhausted");
                break;
            }
            Err(e) => {
                tracing::error!(error = %e, "adapter error");
                metrics.validation_errors.fetch_add(1, Ordering::Relaxed);
                break;
            }
        }
        if flush_due(flush_interval, last_flush.elapsed()) {
            sink.flush().map_err(|e| anyhow::anyhow!(e))?;
            last_flush = Instant::now();
        }
        // Yield so sibling streams sharing a worker thread make progress.
        tokio::task::yield_now().await;
    }

    for ev in bm.flush() {
        handle_event(&meta, ev, preserve_invalid, metrics, sink.as_mut())?;
    }
    sink.flush().map_err(|e| anyhow::anyhow!(e))?;
    let _ = source.close();
    tracing::info!(agent = %stream.name, metrics = %metrics.snapshot(), "agent stopped");
    Ok(())
}

/// Whether a periodic flush is due; a zero interval disables it.
pub(crate) fn flush_due(interval: Duration, since_last: Duration) -> bool {
    !interval.is_zero() && since_last >= interval
}

pub(crate) fn handle_event(
    meta: &EventMeta<'_>,
    ev: BmEvent,
    preserve_invalid: bool,
    metrics: &Metrics,
    sink: &mut dyn Sink,
) -> anyhow::Result<()> {
    match ev {
        BmEvent::MessageObserved {
            message,
            validation,
        } => {
            metrics.messages.fetch_add(1, Ordering::Relaxed);
            if !validation.is_valid() {
                metrics.validation_errors.fetch_add(1, Ordering::Relaxed);
                if !preserve_invalid {
                    return Ok(());
                }
            }
            let normalized = NormalizedEvent::from_message(meta.source, &message, &validation)
                .with_tags(meta.aircraft_id, meta.flight_id);
            sink.send(&normalized).map_err(|e| anyhow::anyhow!(e))?;
            metrics.offloaded.fetch_add(1, Ordering::Relaxed);
        }
        BmEvent::ValidationError { .. } => {
            metrics.validation_errors.fetch_add(1, Ordering::Relaxed);
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periodic_flush_honours_the_interval() {
        let interval = Duration::from_millis(100);
        assert!(!flush_due(interval, Duration::from_millis(99)));
        assert!(flush_due(interval, interval));
        assert!(!flush_due(Duration::ZERO, Duration::from_secs(60)));
    }

    fn parse(toml_src: &str) -> Config {
        Config::from_toml(toml_src).unwrap()
    }

    const STREAMS: &str = "[agent]\nname = \"a\"\npassive_only = true\n\
        [offload]\nsink = \"jsonl\"\nbatch_size = 1\nflush_interval_ms = 0\n\
        [[streams]]\nname = \"one\"\ntype = \"mock\"\nchannel = \"A\"\n\
        [[streams]]\nname = \"two\"\nflight_id = \"f\"\ntype = \"mock\"\nchannel = \"A\"\n";

    #[test]
    fn streams_plan_one_run_each_with_name_fallback_and_hive_default() {
        let runs = plan_streams(&parse(STREAMS)).unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].aircraft_id.as_deref(), Some("one"));
        assert_eq!(runs[1].flight_id.as_deref(), Some("f"));
        assert!(runs.iter().all(|r| r.hive));
    }

    #[test]
    fn legacy_single_adapter_defaults_to_flat_layout() {
        let runs = validate_config(&Config::default()).unwrap();
        assert_eq!(runs.len(), 1);
        assert!(!runs[0].hive);
        assert_eq!(runs[0].aircraft_id, None);
    }

    #[test]
    fn validation_rejects_unknown_layout_and_colliding_streams() {
        let mut config = parse(STREAMS);
        config.offload.layout = Some("tree".into());
        assert!(validate_config(&config).is_err());

        let mut config = parse(STREAMS);
        config.streams[1].name = "one".into();
        config.streams[1].flight_id = None;
        assert!(validate_config(&config).is_err());
    }
}
