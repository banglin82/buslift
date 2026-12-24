//! # milstd1553-bm
//!
//! Passive bus-monitor logic (§4.4.4): reconstructs MIL-STD-1553C messages
//! from a stream of timestamped words and emits a normalized [`BmEvent`]
//! stream (words, messages, validation errors, timing violations). The
//! monitor is vendor-neutral — it consumes [`milstd1553_core::TimestampedWord`]
//! values from any adapter in `milstd1553-io`.

#![forbid(unsafe_code)]

pub mod event;
pub mod monitor;

pub use event::{BmEvent, ErrorContext};
pub use monitor::BusMonitor;
