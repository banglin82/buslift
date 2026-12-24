//! File replay adapter (feature `replay`).
//!
//! Replays a sequence of [`TimestampedWord`]s from a JSONL file — one JSON
//! object per line — enabling golden-vector tests and offline reprocessing of
//! captured bus traffic.

use std::io::BufRead;

use milstd1553_core::TimestampedWord;

use crate::adapter::{AdapterCapabilities, BusAdapter, BusCapture};
use crate::error::AdapterError;

/// Replays timestamped words parsed from JSONL text.
#[derive(Debug, Default)]
pub struct FileReplayAdapter {
    name: String,
    words: std::collections::VecDeque<TimestampedWord>,
    open: bool,
}

impl FileReplayAdapter {
    /// Build a replay adapter from any buffered reader of JSONL lines.
    pub fn from_reader<R: BufRead>(
        name: impl Into<String>,
        reader: R,
    ) -> Result<Self, AdapterError> {
        let mut words = std::collections::VecDeque::new();
        for line in reader.lines() {
            let line = line.map_err(|e| AdapterError::Io(e.to_string()))?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let tw: TimestampedWord =
                serde_json::from_str(trimmed).map_err(|e| AdapterError::Io(e.to_string()))?;
            words.push_back(tw);
        }
        Ok(Self {
            name: name.into(),
            words,
            open: false,
        })
    }

    /// Build a replay adapter from a JSONL string.
    pub fn from_jsonl(name: impl Into<String>, jsonl: &str) -> Result<Self, AdapterError> {
        Self::from_reader(name, jsonl.as_bytes())
    }
}

impl BusAdapter for FileReplayAdapter {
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

impl BusCapture for FileReplayAdapter {
    fn next_word(&mut self) -> Result<Option<TimestampedWord>, AdapterError> {
        if !self.open {
            return Err(AdapterError::NotOpen);
        }
        match self.words.pop_front() {
            Some(w) => Ok(Some(w)),
            None => Err(AdapterError::Exhausted),
        }
    }
}
