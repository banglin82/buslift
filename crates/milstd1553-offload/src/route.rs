//! Stream break-out: filter a single event stream or fan it out into separate
//! isolated streams.
//!
//! A passive monitor sees every transfer on a bus interleaved together. These
//! wrappers let a deployment *isolate* traffic without changing the rest of
//! the pipeline:
//! - [`FilterSink`] forwards only events matching a predicate (e.g. one RT or
//!   one bus), dropping the rest.
//! - [`RouterSink`] fans out to a separate inner sink per stream key, so one
//!   capture becomes many isolated outputs (e.g. one JSONL file per RT
//!   address). Inner sinks are created lazily the first time a key is seen.
//!
//! Both operate on the already-normalized [`NormalizedEvent`], which is tagged
//! with the stream-identifying fields (`bus`, `rt_address`, `subaddress`,
//! `message_type`); see [`StreamKey`].

use std::collections::btree_map::{BTreeMap, Entry};

use crate::record::NormalizedEvent;
use crate::sink::{Sink, SinkError};

/// A dimension of a [`NormalizedEvent`] used to break one capture into
/// separate isolated streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamKey {
    /// Capture source / adapter name.
    Source,
    /// Aircraft / tail identifier (`"unknown"` when the event has none).
    Aircraft,
    /// Flight / sortie identifier (`"unknown"` when the event has none).
    Flight,
    /// Bus channel (`"A"`/`"B"`), isolating redundant buses.
    Bus,
    /// Commanding remote-terminal address (§4.3.3.5.1.2).
    RtAddress,
    /// Subaddress, or `"mode"` for a mode command (§4.3.3.5.1.4).
    Subaddress,
    /// Transfer format / message type (§4.3.3.6).
    MessageType,
}

impl StreamKey {
    /// The stable string key for `event` along this dimension. Mode commands
    /// have no subaddress, so [`StreamKey::Subaddress`] yields `"mode"` for
    /// them rather than a number.
    #[must_use]
    pub fn key_of(self, event: &NormalizedEvent) -> String {
        match self {
            StreamKey::Source => event.source.clone(),
            StreamKey::Aircraft => event
                .aircraft_id
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
            StreamKey::Flight => event
                .flight_id
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
            StreamKey::Bus => event.bus.clone(),
            StreamKey::RtAddress => event.rt_address.to_string(),
            StreamKey::Subaddress => event
                .subaddress
                .map_or_else(|| "mode".to_string(), |sa| sa.to_string()),
            StreamKey::MessageType => event.message_type.clone(),
        }
    }

    /// The Hive partition column name for this dimension (e.g. `rt_address`
    /// in `rt_address=3/`).
    #[must_use]
    pub const fn partition_name(self) -> &'static str {
        match self {
            StreamKey::Source => "source",
            StreamKey::Aircraft => "aircraft_id",
            StreamKey::Flight => "flight_id",
            StreamKey::Bus => "bus",
            StreamKey::RtAddress => "rt_address",
            StreamKey::Subaddress => "subaddress",
            StreamKey::MessageType => "message_type",
        }
    }
}

/// Make `value` safe to use as a single path component: ASCII alphanumerics,
/// `-`, `_` and `.` are kept, everything else becomes `_`, and an empty value
/// or one that would name the current/parent directory becomes `"unknown"`,
/// so a partition value can never escape its base directory.
#[must_use]
pub fn sanitize_partition_value(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if matches!(cleaned.as_str(), "" | "." | "..") {
        "unknown".to_string()
    } else {
        cleaned
    }
}

/// Build a Hive-style partition directory
/// `<base>/<col>=<value>/<col>=<value>/...`, sanitizing each value with
/// [`sanitize_partition_value`].
#[must_use]
pub fn hive_partition_dir(
    base: &std::path::Path,
    partitions: &[(&str, &str)],
) -> std::path::PathBuf {
    partitions
        .iter()
        .fold(base.to_path_buf(), |dir, (col, val)| {
            dir.join(format!("{col}={}", sanitize_partition_value(val)))
        })
}

impl std::str::FromStr for StreamKey {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "source" => Ok(StreamKey::Source),
            "aircraft" | "aircraft_id" | "aircraft-id" | "tail" => Ok(StreamKey::Aircraft),
            "flight" | "flight_id" | "flight-id" | "sortie" => Ok(StreamKey::Flight),
            "bus" | "channel" => Ok(StreamKey::Bus),
            "rt" | "rt_address" | "rt-address" | "rtaddress" => Ok(StreamKey::RtAddress),
            "sa" | "subaddress" | "sub-address" => Ok(StreamKey::Subaddress),
            "message_type" | "message-type" | "messagetype" | "type" => Ok(StreamKey::MessageType),
            other => Err(format!(
                "unknown stream key `{other}` (expected one of: source, aircraft, flight, bus, rt, subaddress, message_type)"
            )),
        }
    }
}

/// Forwards only events matching a predicate to an inner sink; non-matching
/// events are dropped and acknowledged as `Ok`.
///
/// This isolates a single stream (e.g. "only RT 3 on bus A") without affecting
/// the rest of the pipeline. Dropped events are *not* errors — the predicate is
/// a selection filter, not a validation check.
#[derive(Debug)]
pub struct FilterSink<S, F> {
    inner: S,
    predicate: F,
}

impl<S, F> FilterSink<S, F>
where
    S: Sink,
    F: FnMut(&NormalizedEvent) -> bool,
{
    /// Wrap `inner`, forwarding only events for which `predicate` is `true`.
    pub fn new(inner: S, predicate: F) -> Self {
        Self { inner, predicate }
    }

    /// Consume the filter and return the inner sink.
    pub fn into_inner(self) -> S {
        self.inner
    }
}

impl<S, F> Sink for FilterSink<S, F>
where
    S: Sink,
    F: FnMut(&NormalizedEvent) -> bool,
{
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        if (self.predicate)(event) {
            self.inner.send(event)
        } else {
            Ok(())
        }
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        self.inner.flush()
    }
}

/// Fans events out to a separate inner sink per stream key, isolating one
/// capture into many output streams (e.g. one file per RT address).
///
/// `key_fn` maps each event to a route key; the first event for a key creates
/// its sink via `factory` (fallible, so backends like file creation can report
/// errors), and subsequent events with that key reuse it. [`RouterSink::by`]
/// builds the common case of routing along a [`StreamKey`] dimension.
pub struct RouterSink<S, KF, MK> {
    routes: BTreeMap<String, S>,
    key_fn: KF,
    factory: MK,
}

impl<S: std::fmt::Debug, KF, MK> std::fmt::Debug for RouterSink<S, KF, MK> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key function and factory are closures and cannot be formatted;
        // the route map is the informative part.
        f.debug_struct("RouterSink")
            .field("routes", &self.routes)
            .finish_non_exhaustive()
    }
}

impl<S, KF, MK> RouterSink<S, KF, MK>
where
    S: Sink,
    KF: FnMut(&NormalizedEvent) -> String,
    MK: FnMut(&str) -> Result<S, SinkError>,
{
    /// Build a router from an arbitrary key function and a per-key sink
    /// factory.
    pub fn new(key_fn: KF, factory: MK) -> Self {
        Self {
            routes: BTreeMap::new(),
            key_fn,
            factory,
        }
    }

    /// Number of distinct routes (inner sinks) created so far.
    #[must_use]
    pub fn route_count(&self) -> usize {
        self.routes.len()
    }

    /// The route keys created so far, in sorted order.
    pub fn route_keys(&self) -> impl Iterator<Item = &str> {
        self.routes.keys().map(String::as_str)
    }

    /// Borrow the inner sink for `key`, if it has been created.
    #[must_use]
    pub fn route(&self, key: &str) -> Option<&S> {
        self.routes.get(key)
    }

    /// Consume the router and return all inner sinks keyed by route.
    #[must_use]
    pub fn into_routes(self) -> BTreeMap<String, S> {
        self.routes
    }
}

/// A [`RouterSink`] whose key function routes along a fixed [`StreamKey`]
/// dimension (the common case built by [`RouterSink::by`]).
pub type StreamRouter<S, MK> = RouterSink<S, Box<dyn FnMut(&NormalizedEvent) -> String>, MK>;

impl<S, MK> StreamRouter<S, MK>
where
    S: Sink,
    MK: FnMut(&str) -> Result<S, SinkError>,
{
    /// Route events by a [`StreamKey`] dimension, creating one inner sink per
    /// distinct key value via `factory`.
    pub fn by(key: StreamKey, factory: MK) -> Self {
        RouterSink::new(Box::new(move |event| key.key_of(event)), factory)
    }
}

impl<S, KF, MK> Sink for RouterSink<S, KF, MK>
where
    S: Sink,
    KF: FnMut(&NormalizedEvent) -> String,
    MK: FnMut(&str) -> Result<S, SinkError>,
{
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        // Destructure so the route lookup and the factory borrow disjoint
        // fields of `self` (the factory cannot borrow `routes`).
        let Self {
            routes,
            key_fn,
            factory,
        } = self;
        let key = key_fn(event);
        let sink = match routes.entry(key.clone()) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(v) => v.insert(factory(&key)?),
        };
        sink.send(event)
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        for sink in self.routes.values_mut() {
            sink.flush()?;
        }
        Ok(())
    }
}
