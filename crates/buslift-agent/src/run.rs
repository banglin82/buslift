//! The passive capture/decode/validate/offload loop with graceful shutdown.

use std::fs::{File, OpenOptions};
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_io::{BusAdapter, BusCapture, Ch10ReplayAdapter, FileReplayAdapter, MockAdapter};
use milstd1553_offload::{
    Batcher, Ch10Sink, JsonlSink, NatsConfig, NatsHandle, NatsSink, NormalizedEvent,
    PayloadEncoding, RouterSink, Sink, SinkError, StreamKey, TeeSink,
};
use tokio::time::Instant;

use crate::config::Config;

const DEFAULT_NATS_URL: &str = "nats://127.0.0.1:4222";
const DEFAULT_NATS_SUBJECT: &str = "mil1553.raw";
/// Longest capture is held back waiting for room in the NATS publish queue.
const NATS_BACKPRESSURE: Duration = Duration::from_secs(1);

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
    /// Events or flushes the live publisher could not accept.
    pub sink_errors: AtomicU64,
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
            "sink_errors": self.sink_errors.load(Ordering::Relaxed),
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

/// The configured sink, plus the publisher control when it streams to NATS.
struct Output {
    sink: Box<dyn Sink>,
    nats: Option<NatsHandle>,
    /// Set while the publish queue stays full, so capture stops waiting on it.
    stalled: bool,
}

fn stream_key(config: &Config) -> anyhow::Result<Option<StreamKey>> {
    config
        .offload
        .split_by
        .as_deref()
        .map(|s| {
            s.parse()
                .map_err(|e: String| anyhow::anyhow!("offload.split_by: {e}"))
        })
        .transpose()
}

/// A Chapter 10 recording at `path`. An existing recording is never
/// overwritten, since it may be an earlier archive or the replay input.
fn open_ch10(path: &str) -> anyhow::Result<Ch10Sink<BufWriter<File>>> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|e| anyhow::anyhow!("cannot open recording {path}: {e}"))?;
    if file.metadata()?.len() > 0 {
        anyhow::bail!("recording {path} already exists; move it or choose another path");
    }
    Ok(Ch10Sink::new(BufWriter::new(file)))
}

async fn open_nats(config: &Config) -> anyhow::Result<NatsSink> {
    let offload = &config.offload;
    let encoding: PayloadEncoding = offload
        .encoding
        .as_deref()
        .map(str::parse)
        .transpose()
        .map_err(|e: String| anyhow::anyhow!("offload.encoding: {e}"))?
        .unwrap_or_default();
    let subject = offload.subject.as_deref().unwrap_or(DEFAULT_NATS_SUBJECT);
    let url = offload.nats_url.as_deref().unwrap_or(DEFAULT_NATS_URL);
    let mut nats = NatsConfig::new(url, subject).with_encoding(encoding);
    if let Some(key) = stream_key(config)? {
        nats = nats.with_split_by(key);
    }
    let sink = NatsSink::connect(nats).await?;
    tracing::info!(subject = %subject, encoding = %encoding, "publishing to NATS");
    Ok(sink)
}

/// Build the offload sink described by the config, teeing into the Chapter 10
/// archive when one is set.
async fn open_output(config: &Config) -> anyhow::Result<Output> {
    let mut nats = None;
    let mut sink: Box<dyn Sink> = match config.offload.sink.as_str() {
        "nats" => {
            let sink = open_nats(config).await?;
            nats = Some(sink.handle());
            Box::new(sink)
        }
        "ch10" => {
            if config.offload.split_by.is_some() {
                anyhow::bail!("offload.split_by is not supported by the ch10 sink");
            }
            let path = config.offload.ch10_path.as_deref().ok_or_else(|| {
                anyhow::anyhow!("offload.ch10_path is required for sink = \"ch10\"")
            })?;
            Box::new(open_ch10(path)?)
        }
        other => {
            if other != "jsonl" && other != "stdout" {
                tracing::warn!(
                    sink = %other,
                    "configured sink is a scaffold; falling back to jsonl/stdout"
                );
            }
            open_jsonl(config)?
        }
    };
    // Not for NATS, which has its own queue: a batch would hold events back
    // from the archive and overrun that queue. The archive is never batched.
    if nats.is_none() && config.offload.batch_size > 1 {
        sink = Box::new(Batcher::new(sink, config.offload.batch_size));
    }
    if let Some(path) = config.offload.ch10_archive_path.as_deref() {
        // The archive goes first so that its errors are the ones reported.
        sink = Box::new(TeeSink::new(open_ch10(path)?, sink));
        tracing::info!(path = %path, "archiving to Chapter 10");
    }
    Ok(Output {
        sink,
        nats,
        stalled: false,
    })
}

/// Without `split_by` this is a single JSONL stream on stdout; with it, the
/// capture is fanned out into one `<split_dir>/<key>.jsonl` file per stream key
/// (bus / RT / subaddress / message type), isolating the streams from one
/// another.
fn open_jsonl(config: &Config) -> anyhow::Result<Box<dyn Sink>> {
    let Some(key) = stream_key(config)? else {
        return Ok(Box::new(JsonlSink::new(std::io::stdout())));
    };
    let dir = PathBuf::from(
        config
            .offload
            .split_dir
            .clone()
            .unwrap_or_else(|| "streams".to_string()),
    );
    std::fs::create_dir_all(&dir)?;
    tracing::info!(split_by = ?key, dir = %dir.display(), "offloading to isolated per-stream files");
    let router = RouterSink::by(key, move |route: &str| {
        let path = dir.join(format!("{}.jsonl", sanitize_key(route)));
        let file = File::create(&path)
            .map_err(|e| SinkError::Permanent(format!("cannot open {}: {e}", path.display())))?;
        Ok(JsonlSink::new(BufWriter::new(file)))
    });
    Ok(Box::new(router))
}

impl Output {
    /// Hold capture back while the publish queue is full. A queue that stays
    /// full (broker unreachable) is only waited on once until it drains.
    async fn wait_for_room(&mut self) {
        let Some(nats) = &self.nats else {
            return;
        };
        if nats.capacity() > 0 {
            self.stalled = false;
        } else if !self.stalled {
            self.stalled = !nats.wait_for_capacity(NATS_BACKPRESSURE).await;
        }
    }

    /// A live publisher outage must not stop capture or archiving, so its
    /// transient errors are counted; anything else is fatal.
    fn tolerate(&self, result: Result<(), SinkError>, metrics: &Metrics) -> anyhow::Result<bool> {
        match result {
            Ok(()) => Ok(true),
            Err(e) if self.nats.is_some() && e.is_transient() => {
                let count = metrics.sink_errors.fetch_add(1, Ordering::Relaxed);
                if count.is_multiple_of(1000) {
                    tracing::warn!(error = %e, total = count + 1, "offload failed; continuing");
                }
                Ok(false)
            }
            Err(e) => Err(anyhow::anyhow!(e)),
        }
    }

    /// Persist everything and wait for the live publisher to drain.
    async fn finish(&mut self) -> anyhow::Result<()> {
        let Some(nats) = &self.nats else {
            return self.sink.flush().map_err(|e| anyhow::anyhow!(e));
        };
        // Write the archive before waiting on a broker that may be gone.
        // Publisher errors from this first attempt are reported below.
        let _ = self.sink.flush();
        let published = nats.flush_async().await;
        self.sink.flush()?;
        published?;
        Ok(())
    }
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

    let mut source = open_source(&config)?;
    let mut output = open_output(&config).await?;

    tracing::info!(agent = %config.agent.name, "agent started (passive capture)");

    let captured = capture(&config, source.as_mut(), &mut output, &metrics, &shutdown).await;
    if let Err(e) = source.close() {
        tracing::warn!(error = %e, "closing capture source failed");
    }
    // Flush even after a capture error, so what was recorded is kept.
    let finished = output.finish().await;
    captured?;
    finished?;
    tracing::info!(metrics = %metrics.snapshot(), "agent stopped");
    Ok(())
}

async fn capture(
    config: &Config,
    source: &mut dyn Source,
    output: &mut Output,
    metrics: &Metrics,
    shutdown: &AtomicBool,
) -> anyhow::Result<()> {
    let mut bm = BusMonitor::new();
    let flush_interval = Duration::from_millis(config.offload.flush_interval_ms);
    let mut last_flush = Instant::now();

    while !shutdown.load(Ordering::Relaxed) {
        match source.next_word() {
            Ok(Some(word)) => {
                metrics.words.fetch_add(1, Ordering::Relaxed);
                for ev in bm.push(word) {
                    handle_event(config, ev, metrics, output).await?;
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
            let flushed = output.sink.flush();
            output.tolerate(flushed, metrics)?;
            last_flush = Instant::now();
        }
    }

    // Surface messages still incomplete at end of capture.
    for ev in bm.flush() {
        handle_event(config, ev, metrics, output).await?;
    }
    Ok(())
}

/// Whether a periodic flush is due; a zero interval disables it.
fn flush_due(interval: Duration, since_last: Duration) -> bool {
    !interval.is_zero() && since_last >= interval
}

async fn handle_event(
    config: &Config,
    ev: BmEvent,
    metrics: &Metrics,
    output: &mut Output,
) -> anyhow::Result<()> {
    match ev {
        BmEvent::MessageObserved {
            message,
            validation,
        } => {
            metrics.messages.fetch_add(1, Ordering::Relaxed);
            if !validation.is_valid() {
                metrics.validation_errors.fetch_add(1, Ordering::Relaxed);
                if !config.decode.preserve_invalid {
                    return Ok(());
                }
            }
            let normalized =
                NormalizedEvent::from_message(&config.agent.name, &message, &validation);
            output.wait_for_room().await;
            let sent = output.sink.send(&normalized);
            if output.tolerate(sent, metrics)? {
                metrics.offloaded.fetch_add(1, Ordering::Relaxed);
            }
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
