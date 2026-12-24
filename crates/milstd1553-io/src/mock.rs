//! In-memory mock adapter for tests and simulation.

use std::collections::VecDeque;

use milstd1553_core::TimestampedWord;

use crate::adapter::{AdapterCapabilities, BusAdapter, BusCapture};
use crate::error::AdapterError;

/// A passive, in-memory adapter that yields a predetermined sequence of
/// timestamped words. Used to test the decode/validate/offload pipeline
/// without physical hardware.
#[derive(Debug, Default)]
pub struct MockAdapter {
    name: String,
    queue: VecDeque<TimestampedWord>,
    open: bool,
}

impl MockAdapter {
    /// Create a mock adapter named `name` preloaded with `words`.
    pub fn new(name: impl Into<String>, words: impl IntoIterator<Item = TimestampedWord>) -> Self {
        Self {
            name: name.into(),
            queue: words.into_iter().collect(),
            open: false,
        }
    }

    /// Push an additional word onto the back of the queue.
    pub fn push(&mut self, word: TimestampedWord) {
        self.queue.push_back(word);
    }

    /// Number of words still queued.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.queue.len()
    }
}

impl BusAdapter for MockAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::passive(self.name.clone())
    }

    fn open(&mut self) -> Result<(), AdapterError> {
        self.open = true;
        Ok(())
    }

    fn close(&mut self) -> Result<(), AdapterError> {
        self.open = false;
        Ok(())
    }
}

impl BusCapture for MockAdapter {
    fn next_word(&mut self) -> Result<Option<TimestampedWord>, AdapterError> {
        if !self.open {
            return Err(AdapterError::NotOpen);
        }
        Ok(self.queue.pop_front())
    }
}
