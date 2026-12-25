//! Live publishing of normalized events to a NATS server.
//!
//! [`NatsSink::send`] never blocks: it encodes the event and hands it to a
//! background task through a bounded queue, returning a transient error when
//! the queue is full. Delivery is core NATS (at most once): a successful
//! [`NatsSink::flush_async`] means the events were written to the connection,
//! not that any subscriber received them.

use std::time::{Duration, Instant};

use async_nats::{Client, HeaderMap};
use tokio::runtime::Handle;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::encode::PayloadEncoding;
use crate::record::NormalizedEvent;
use crate::route::StreamKey;
use crate::sink::{Sink, SinkError};

const DEFAULT_QUEUE_CAPACITY: usize = 1024;
const DEFAULT_FLUSH_TIMEOUT: Duration = Duration::from_secs(10);

/// Connection and publishing settings for a [`NatsSink`].
#[derive(Debug, Clone)]
pub struct NatsConfig {
    /// Server URL, e.g. `nats://127.0.0.1:4222`.
    pub url: String,
    /// Subject to publish on, or the prefix when `split_by` is set.
    pub subject: String,
    /// Payload wire format.
    pub encoding: PayloadEncoding,
    /// Publish each stream to `<subject>.<key>`.
    pub split_by: Option<StreamKey>,
    /// Events that may be waiting for the publisher task.
    pub queue_capacity: usize,
    /// Longest a flush waits for the queue to drain.
    pub flush_timeout: Duration,
}

impl NatsConfig {
    /// JSON on a single subject.
    pub fn new(url: impl Into<String>, subject: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            subject: subject.into(),
            encoding: PayloadEncoding::default(),
            split_by: None,
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            flush_timeout: DEFAULT_FLUSH_TIMEOUT,
        }
    }

    /// Set the payload wire format.
    #[must_use]
    pub fn with_encoding(mut self, encoding: PayloadEncoding) -> Self {
        self.encoding = encoding;
        self
    }

    /// Publish each stream along `key` to its own subject.
    #[must_use]
    pub fn with_split_by(mut self, key: StreamKey) -> Self {
        self.split_by = Some(key);
        self
    }

    /// Set the publish queue length (at least 1).
    #[must_use]
    pub fn with_queue_capacity(mut self, capacity: usize) -> Self {
        self.queue_capacity = capacity;
        self
    }

    /// The subject `event` is published on.
    #[must_use]
    pub fn subject_for(&self, event: &NormalizedEvent) -> String {
        let Some(split_by) = self.split_by else {
            return self.subject.clone();
        };
        let key: String = split_by
            .key_of(event)
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let key = if key.is_empty() { "unknown" } else { &key };
        format!("{}.{key}", self.subject)
    }
}

#[derive(Debug)]
enum Command {
    Publish {
        subject: String,
        headers: HeaderMap,
        payload: Vec<u8>,
    },
    Flush(oneshot::Sender<Result<(), SinkError>>),
    Close,
}

/// Cloneable control over a [`NatsSink`]'s publisher, usable after the sink has
/// been boxed or wrapped.
#[derive(Debug, Clone)]
pub struct NatsHandle {
    tx: mpsc::Sender<Command>,
    flush_timeout: Duration,
}

impl NatsHandle {
    /// Free slots in the publish queue.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.tx.capacity()
    }

    /// Wait up to `timeout` for a free queue slot; `false` if none appeared.
    pub async fn wait_for_capacity(&self, timeout: Duration) -> bool {
        tokio::time::timeout(timeout, self.tx.reserve())
            .await
            .is_ok_and(|permit| permit.is_ok())
    }

    /// Publish everything queued and flush the connection.
    ///
    /// # Errors
    /// [`SinkError::Transient`] if this takes longer than the flush timeout or
    /// the connection cannot be flushed, and [`SinkError::Permanent`] if events
    /// were rejected since the last reported flush.
    pub async fn flush_async(&self) -> Result<(), SinkError> {
        let drain = async {
            let (reply, result) = oneshot::channel();
            self.tx
                .send(Command::Flush(reply))
                .await
                .map_err(|_| closed())?;
            result.await.map_err(|_| closed())?
        };
        tokio::time::timeout(self.flush_timeout, drain)
            .await
            .map_err(|_| timed_out())?
    }
}

/// Publishes events to NATS from a background Tokio task.
#[derive(Debug)]
pub struct NatsSink {
    config: NatsConfig,
    handle: NatsHandle,
    task: JoinHandle<()>,
}

impl NatsSink {
    /// Connect to the server and start the publisher task.
    ///
    /// # Errors
    /// [`SinkError::Permanent`] for an unusable subject, or
    /// [`SinkError::Transient`] if the server cannot be reached.
    pub async fn connect(config: NatsConfig) -> Result<Self, SinkError> {
        if config.subject.is_empty() || config.subject.contains(char::is_whitespace) {
            return Err(SinkError::Permanent(format!(
                "invalid NATS subject {:?}",
                config.subject
            )));
        }
        let client = async_nats::connect(config.url.as_str())
            .await
            .map_err(|e| SinkError::Transient(format!("NATS connect: {e}")))?;
        Ok(Self::from_client(client, config))
    }

    /// Publish through an existing client. `config.url` is not used.
    ///
    /// # Panics
    /// Panics if called outside a Tokio runtime.
    #[must_use]
    pub fn from_client(client: Client, config: NatsConfig) -> Self {
        let (tx, rx) = mpsc::channel(config.queue_capacity.max(1));
        Self {
            handle: NatsHandle {
                tx,
                flush_timeout: config.flush_timeout,
            },
            task: tokio::spawn(publish(client, rx)),
            config,
        }
    }

    /// Control handle for this sink's publisher.
    #[must_use]
    pub fn handle(&self) -> NatsHandle {
        self.handle.clone()
    }

    /// See [`NatsHandle::flush_async`].
    ///
    /// # Errors
    /// As [`NatsHandle::flush_async`].
    pub async fn flush_async(&mut self) -> Result<(), SinkError> {
        self.handle.flush_async().await
    }

    /// Flush and stop the publisher task.
    ///
    /// # Errors
    /// As [`NatsHandle::flush_async`]. The task is stopped either way.
    pub async fn close(mut self) -> Result<(), SinkError> {
        let flushed = self.handle.flush_async().await;
        let stopped = async {
            let _ = self.handle.tx.send(Command::Close).await;
            let _ = (&mut self.task).await;
        };
        if tokio::time::timeout(self.handle.flush_timeout, stopped)
            .await
            .is_err()
        {
            self.task.abort();
        }
        flushed
    }

    fn enqueue(&self, command: Command) -> Result<(), SinkError> {
        self.handle.tx.try_send(command).map_err(|e| match e {
            TrySendError::Full(_) => SinkError::Transient("NATS publish queue is full".into()),
            TrySendError::Closed(_) => closed(),
        })
    }
}

impl Sink for NatsSink {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        let payload = self.config.encoding.encode(event)?;
        let mut headers = HeaderMap::new();
        for (name, value) in [
            ("Content-Type", self.config.encoding.content_type()),
            ("X-Buslift-Schema-Version", &event.schema_version),
            ("X-Buslift-Source", &event.source),
            ("X-Buslift-Bus", &event.bus),
        ] {
            // Header values may not contain line breaks.
            headers.insert(name, value.replace(['\r', '\n'], " "));
        }
        self.enqueue(Command::Publish {
            subject: self.config.subject_for(event),
            headers,
            payload,
        })
    }

    /// Inside a Tokio runtime this only requests a flush and returns at once;
    /// await [`NatsSink::flush_async`] to learn the outcome. Outside one it
    /// waits, which requires the publisher's runtime to be running on other
    /// threads.
    fn flush(&mut self) -> Result<(), SinkError> {
        let (reply, mut result) = oneshot::channel();
        self.enqueue(Command::Flush(reply))?;
        if Handle::try_current().is_ok() {
            return Ok(());
        }
        let deadline = Instant::now() + self.handle.flush_timeout;
        loop {
            match result.try_recv() {
                Ok(outcome) => return outcome,
                Err(oneshot::error::TryRecvError::Closed) => return Err(closed()),
                Err(oneshot::error::TryRecvError::Empty) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(oneshot::error::TryRecvError::Empty) => return Err(timed_out()),
            }
        }
    }
}

fn closed() -> SinkError {
    SinkError::Transient("NATS publisher has stopped".into())
}

fn timed_out() -> SinkError {
    SinkError::Transient("NATS flush timed out".into())
}

/// Drain the queue into the client until told to stop or every sender is gone.
async fn publish(client: Client, mut rx: mpsc::Receiver<Command>) {
    // Publishes rejected since a flush last reported them.
    let mut rejected: Option<(u64, String)> = None;
    while let Some(command) = rx.recv().await {
        match command {
            Command::Publish {
                subject,
                headers,
                payload,
            } => {
                if let Err(e) = client
                    .publish_with_headers(subject, headers, payload.into())
                    .await
                {
                    let count = rejected.map_or(0, |(count, _)| count);
                    rejected = Some((count + 1, e.to_string()));
                }
            }
            Command::Flush(reply) => {
                let flushed = client
                    .flush()
                    .await
                    .map_err(|e| SinkError::Transient(format!("NATS flush: {e}")));
                let outcome = match &rejected {
                    Some((count, e)) => Err(SinkError::Permanent(format!(
                        "{count} event(s) rejected by the NATS client: {e}"
                    ))),
                    None => flushed,
                };
                // Keep the failure if nobody is waiting to hear about it.
                if reply.send(outcome).is_ok() {
                    rejected = None;
                }
            }
            Command::Close => break,
        }
    }
    let _ = client.flush().await;
}
