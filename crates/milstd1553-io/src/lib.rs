//! # milstd1553-io
//!
//! Vendor-neutral hardware abstraction layer (HAL) for MIL-STD-1553C bus
//! adapters. The design is **passive-first**: the core capture trait,
//! [`BusCapture`], is read-only and models the bus-monitor role (§4.4.4),
//! which receives traffic and extracts information strictly for off-line use.
//!
//! Any ability to *transmit* onto a bus is gated behind the
//! `unstable-hardware` feature and the explicit `TransmitCapable` trait, so
//! the default build cannot drive a bus. See `docs/safety.md`.
//!
//! Concrete adapters provided here:
//! - [`MockAdapter`]: an in-memory adapter for tests and simulation.
//! - [`FileReplayAdapter`] (feature `replay`): replays timestamped words from
//!   a JSONL golden-vector file.
//!
//! Real vendor devices are represented by [`PlaceholderAdapter`] with clearly
//! marked `TODO` integration boundaries.

#![forbid(unsafe_code)]

pub mod adapter;
pub mod error;
pub mod mock;
pub mod placeholder;

#[cfg(feature = "replay")]
pub mod replay;

#[cfg(feature = "ch10")]
pub mod ch10_replay;

pub use adapter::{AdapterCapabilities, BusAdapter, BusCapture, TimestampSource};
pub use error::AdapterError;
pub use mock::MockAdapter;
pub use placeholder::PlaceholderAdapter;

#[cfg(feature = "replay")]
pub use replay::FileReplayAdapter;

#[cfg(feature = "ch10")]
pub use ch10_replay::{Ch10PacketDecoder, Ch10ReplayAdapter};

#[cfg(feature = "unstable-hardware")]
pub use adapter::TransmitCapable;
