//! # milstd1553-sim
//!
//! Simulation and test support for MIL-STD-1553C: deterministic [`fixtures`]
//! that build well-formed (and deliberately malformed) word sequences, and
//! optional property-based generators in the `generators` module (feature
//! `proptest`).
//!
//! These helpers let the rest of the workspace be tested end-to-end — capture
//! → decode → validate → reconstruct → offload — without physical hardware.

#![forbid(unsafe_code)]

pub mod fixtures;
pub mod golden;
pub mod import;

#[cfg(feature = "proptest")]
pub mod generators;
