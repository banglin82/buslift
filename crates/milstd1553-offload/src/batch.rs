//! Batching and dead-letter wrappers around any [`Sink`].

use crate::record::NormalizedEvent;
use crate::sink::{Sink, SinkError};

/// Buffers events and flushes them to an inner sink once the batch is full.
///
/// Backpressure is expressed by [`Batcher::is_full`]: a producer can check it
/// and stop pulling new traffic until a flush drains the buffer.
#[derive(Debug)]
pub struct Batcher<S: Sink> {
    inner: S,
    capacity: usize,
    buffer: Vec<NormalizedEvent>,
}

impl<S: Sink> Batcher<S> {
    /// Wrap `inner`, flushing whenever `capacity` events have accumulated.
    #[must_use]
    pub fn new(inner: S, capacity: usize) -> Self {
        Self {
            inner,
            capacity: capacity.max(1),
            buffer: Vec::new(),
        }
    }

    /// `true` when the buffer has reached capacity (backpressure signal).
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.buffer.len() >= self.capacity
    }

    /// Number of buffered events not yet flushed.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.buffer.len()
    }
}

impl<S: Sink> Sink for Batcher<S> {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        self.buffer.push(event.clone());
        if self.buffer.len() >= self.capacity {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        // Forward events one at a time. If the inner sink fails partway through,
        // remove only the events already accepted and keep the failed event
        // (and everything after it) buffered, so nothing is silently dropped —
        // the caller can retry, dead-letter, or apply backpressure.
        let mut sent = 0;
        while sent < self.buffer.len() {
            if let Err(e) = self.inner.send(&self.buffer[sent]) {
                self.buffer.drain(..sent);
                return Err(e);
            }
            sent += 1;
        }
        self.buffer.clear();
        self.inner.flush()
    }
}

/// Routes events that the primary sink rejects permanently to a secondary
/// (dead-letter) sink, so malformed/unsendable traffic is never silently
/// dropped.
#[derive(Debug)]
pub struct DeadLetterSink<P: Sink, D: Sink> {
    primary: P,
    dead_letter: D,
}

impl<P: Sink, D: Sink> DeadLetterSink<P, D> {
    /// Wrap a primary sink with a dead-letter fallback.
    pub fn new(primary: P, dead_letter: D) -> Self {
        Self {
            primary,
            dead_letter,
        }
    }
}

impl<P: Sink, D: Sink> Sink for DeadLetterSink<P, D> {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        match self.primary.send(event) {
            Ok(()) => Ok(()),
            // Permanent failures are dead-lettered; transient ones propagate
            // so a retry policy upstream can handle them.
            Err(e) if !e.is_transient() => self.dead_letter.send(event),
            Err(e) => Err(e),
        }
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        self.primary.flush()?;
        self.dead_letter.flush()
    }
}
/// Sends every event to two sinks, e.g. a primary columnar sink plus an
/// archival `.ch10` writer.
///
/// Both sinks always receive the event: an error from the primary does not
/// stop the secondary, and the primary's error (if any) is returned first.
#[derive(Debug)]
pub struct TeeSink<A, B> {
    primary: A,
    secondary: B,
}

impl<A, B> TeeSink<A, B> {
    /// Tee `primary` and `secondary`.
    pub fn new(primary: A, secondary: B) -> Self {
        Self { primary, secondary }
    }

    /// Consume the tee and return both sinks.
    pub fn into_inner(self) -> (A, B) {
        (self.primary, self.secondary)
    }
}

impl<A: Sink, B: Sink> Sink for TeeSink<A, B> {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        let a = self.primary.send(event);
        let b = self.secondary.send(event);
        a.and(b)
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        let a = self.primary.flush();
        let b = self.secondary.flush();
        a.and(b)
    }
}
