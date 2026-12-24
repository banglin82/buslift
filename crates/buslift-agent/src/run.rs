//! The passive capture/decode/validate/offload loop with graceful shutdown.

use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_io::{BusAdapter, BusCapture, Ch10ReplayAdapter, FileReplayAdapter, MockAdapter};
use milstd1553_offload::{
    Batcher, JsonlSink, NormalizedEvent, RouterSink, Sink, SinkError, StreamKey,
};
use tokio::time::Instant;

use crate::config::Config;

/// Runtime counters surfaced by the health check / metrics scaffold.
#[derive(Debug, Default)]
pub struct Metrics {
    /// Words observed on the bus.
    pub words: AtomicU64,
    /// Complete messages reconstructed.
    pub messages: AtomicU64,
    /// Validation errors emitted.
    pub validation_errors: AtomicU64,
    /// Events offloaded to the sink.
    pub offloaded: AtomicU64,
}

impl Metrics {
    /// A snapshot of the counters as a JSON value (used by the health check).
    #[must_use]
    pub fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "words": self.words.load(Ordering::Relaxed),
            "messages": self.messages.load(Ordering::Relaxed),
            "validation_errors": self.validation_errors.load(Ordering::Relaxed),
            "offloaded": self.offloaded.load(Ordering::Relaxed),
        })
    }
}

/// A capture source the agent can also close on exit.
trait Source: BusAdapter + BusCapture + Send {}

impl<T: BusAdapter + BusCapture + Send> Source for T {}

/// Build the capture source described by the config. Both supported adapters
/// are passive (read-only).
fn open_source(config: &Config) -> anyhow::Result<Box<dyn Source>> {
    match config.adapter.r#type.as_str() {
        "replay" => {
            let path =
                config.adapter.path.as_deref().ok_or_else(|| {
                    anyhow::anyhow!("adapter.path is required for type = \"replay\"")
                })?;
            let text = std::fs::read_to_string(path)?;
            let mut adapter = FileReplayAdapter::from_jsonl(path, &text)?;
            adapter.open()?;
            Ok(Box::new(adapter))
        }
        "ch10" => {
            let path =
                config.adapter.path.as_deref().ok_or_else(|| {
                    anyhow::anyhow!("adapter.path is required for type = \"ch10\"")
                })?;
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
                "unsupported adapter type `{other}` (passive adapters: mock, replay, ch10)"
            )
        }
    }
}

/// Sanitize a stream-route key into a safe file-name stem (keys are short
/// tokens like `A`, `3`, `mode`, `bc_to_rt`, but we defend against anything
/// unexpected so a route can never escape `split_dir`).
fn sanitize_key(key: &str) -> String {
    let cleaned: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

/// Build the offload sink described by the config. Without `split_by` this is a
/// single JSONL stream on stdout; with it, the capture is fanned out into one
/// `<split_dir>/<key>.jsonl` file per stream key (bus / RT / subaddress /
/// message type), isolating the streams from one another.
fn open_sink(config: &Config) -> anyhow::Result<Box<dyn Sink>> {
    let Some(split_by) = config.offload.split_by.as_deref() else {
        return Ok(Box::new(JsonlSink::new(std::io::stdout())));
    };
    let key: StreamKey = split_by
        .parse()
        .map_err(|e: String| anyhow::anyhow!("offload.split_by: {e}"))?;
    let dir = PathBuf::from(
        config
            .offload
            .split_dir
            .clone()
            .unwrap_or_else(|| "streams".to_string()),
    );
    std::fs::create_dir_all(&dir)?;
    tracing::info!(split_by = %split_by, dir = %dir.display(), "offloading to isolated per-stream files");
    let router = RouterSink::by(key, move |route: &str| {
        let path = dir.join(format!("{}.jsonl", sanitize_key(route)));
        let file = File::create(&path)
            .map_err(|e| SinkError::Permanent(format!("cannot open {}: {e}", path.display())))?;
        Ok(JsonlSink::new(BufWriter::new(file)))
    });
    Ok(Box::new(router))
}

/// Run the agent until the capture source is exhausted or `shutdown` is set.
///
/// # Errors
/// Returns an error if the source cannot be opened or offload fails fatally.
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
    if config.offload.sink != "jsonl" && config.offload.sink != "stdout" {
        tracing::warn!(
            sink = %config.offload.sink,
            "configured sink is a scaffold; falling back to jsonl/stdout"
        );
    }

    let mut source = open_source(&config)?;
    let mut bm = BusMonitor::new();
    let mut sink = open_sink(&config)?;
    if config.offload.batch_size > 1 {
        sink = Box::new(Batcher::new(sink, config.offload.batch_size));
    }
    let preserve_invalid = config.decode.preserve_invalid;
    let flush_interval = Duration::from_millis(config.offload.flush_interval_ms);
    let mut last_flush = Instant::now();
    let source_name = config.agent.name.clone();

    tracing::info!(agent = %source_name, "agent started (passive capture)");

    while !shutdown.load(Ordering::Relaxed) {
        match source.next_word() {
            Ok(Some(word)) => {
                metrics.words.fetch_add(1, Ordering::Relaxed);
                for ev in bm.push(word) {
                    handle_event(&source_name, ev, preserve_invalid, &metrics, sink.as_mut())?;
                }
            }
            Ok(None) => {
                // No word currently available; sleep briefly so an idle bus
                // does not busy-spin, and remain responsive to shutdown.
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Err(milstd1553_io::AdapterError::Exhausted) => {
                tracing::info!("capture source exhausted");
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
    }

    for ev in bm.flush() {
        handle_event(&source_name, ev, preserve_invalid, &metrics, sink.as_mut())?;
    }
    sink.flush().map_err(|e| anyhow::anyhow!(e))?;
    let _ = source.close();
    tracing::info!(metrics = %metrics.snapshot(), "agent stopped");
    Ok(())
}

/// Whether a periodic flush is due; a zero interval disables it.
fn flush_due(interval: Duration, since_last: Duration) -> bool {
    !interval.is_zero() && since_last >= interval
}

fn handle_event(
    source: &str,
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
            let normalized = NormalizedEvent::from_message(source, &message, &validation);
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
}
