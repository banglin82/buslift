//! Built-in sinks: JSONL writer (stdout/file) and in-memory (tests).

use std::io::Write;

use crate::record::NormalizedEvent;
use crate::sink::{Sink, SinkError};

/// Writes each event as a JSON line to any [`Write`] (stdout, a file, a
/// pipe). This is the always-available baseline sink.
#[derive(Debug)]
pub struct JsonlSink<W: Write> {
    writer: W,
}

impl<W: Write> JsonlSink<W> {
    /// Wrap a writer.
    pub fn new(writer: W) -> Self {
        Self { writer }
    }

    /// Consume the sink and return the inner writer.
    pub fn into_inner(self) -> W {
        self.writer
    }
}

impl<W: Write> Sink for JsonlSink<W> {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        let line = event
            .to_json_line()
            .map_err(|e| SinkError::Serialize(e.to_string()))?;
        self.writer
            .write_all(line.as_bytes())
            .and_then(|()| self.writer.write_all(b"\n"))
            .map_err(|e| SinkError::Transient(e.to_string()))
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        self.writer
            .flush()
            .map_err(|e| SinkError::Transient(e.to_string()))
    }
}

/// An in-memory sink that retains every event. Useful for tests and for the
/// CLI `offload-test` command.
#[derive(Debug, Default)]
pub struct MemorySink {
    /// All events received, in order.
    pub events: Vec<NormalizedEvent>,
}

impl MemorySink {
    /// Create an empty memory sink.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Sink for MemorySink {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        self.events.push(event.clone());
        Ok(())
    }
}
