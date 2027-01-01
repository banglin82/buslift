//! Live Chapter 10 over UDP: per-source demultiplexing into isolated
//! per-aircraft pipelines with flight rotation.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use irig106::{MultiSourceReassembler, SourceStreamId};
use milstd1553_bm::BusMonitor;
use milstd1553_io::Ch10PacketDecoder;
use milstd1553_offload::sanitize_partition_value;
use tokio::net::UdpSocket;
use tokio::time::Instant;

use crate::config::AdapterConfig;
use crate::flight::{RawCh10Archive, flight_id_for_seq, utc_flight_id_now};
use crate::metrics::Metrics;
use crate::output::{BoxedSink, SinkKind, ch10_flight_path, open_sink, with_batching};
use crate::run::{EventMeta, StreamRun, flush_due, handle_event, primary_flight_id};

/// One aircraft observed over `ch10-udp`: its own packet decoder, bus monitor
/// and sinks, rotated to fresh outputs for each flight.
pub(crate) struct UdpAircraftPipeline {
    aircraft_id: String,
    flight_seq: u32,
    start_utc: String,
    active_flight_id: Option<String>,
    seen_non_tmats: bool,
    last_packet_at: Option<Instant>,
    decoder: Ch10PacketDecoder,
    bm: BusMonitor,
    sink: BoxedSink,
    raw_archive: Option<RawCh10Archive>,
}

impl std::fmt::Debug for UdpAircraftPipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UdpAircraftPipeline")
            .field("aircraft_id", &self.aircraft_id)
            .field("flight_seq", &self.flight_seq)
            .finish_non_exhaustive()
    }
}

/// Outputs of one flight of one aircraft.
pub(crate) struct FlightOutputs {
    flight_id: Option<String>,
    sink: BoxedSink,
    raw_archive: Option<RawCh10Archive>,
}

pub(crate) fn open_flight_outputs(
    stream: &StreamRun,
    aircraft_id: &str,
    start_utc: &str,
    seq: u32,
) -> anyhow::Result<FlightOutputs> {
    let flight_id = primary_flight_id(stream, start_utc, seq);
    let layout = stream.layout_for(Some(aircraft_id), flight_id.as_deref());
    let sink = with_batching(open_sink(&stream.offload, &layout)?, &stream.offload);
    let raw_archive = match &stream.offload.ch10_archive_dir {
        Some(dir) => {
            let archive_flight = flight_id_for_seq(stream.flight_id.as_deref(), start_utc, seq);
            let path = ch10_flight_path(
                Path::new(dir),
                stream.hive,
                Some(aircraft_id),
                &archive_flight,
            );
            Some(RawCh10Archive::create(&path)?)
        }
        None => None,
    };
    Ok(FlightOutputs {
        flight_id,
        sink,
        raw_archive,
    })
}

impl UdpAircraftPipeline {
    /// Route one reassembled Chapter 11 packet: rotate to a new flight when
    /// triggered, archive it verbatim, then decode and offload its messages.
    fn process_packet(
        &mut self,
        stream: &StreamRun,
        packet: &[u8],
        now: Instant,
        metrics: &Metrics,
    ) -> anyhow::Result<()> {
        let is_tmats = irig106::PacketHeader::parse(packet).is_ok_and(|h| {
            h.data_type == irig106::body::data_type::COMPUTER_GENERATED_FORMAT_1_TMATS
        });
        let gap_triggered = self.seen_non_tmats
            && stream.adapter.flight_gap_ms.is_some_and(|gap| {
                self.last_packet_at
                    .is_some_and(|prev| now.duration_since(prev) >= Duration::from_millis(gap))
            });
        let tmats_triggered = stream.adapter.rotate_on_tmats && is_tmats && self.seen_non_tmats;
        if gap_triggered || tmats_triggered {
            self.rotate_flight(stream, metrics)?;
        }
        self.last_packet_at = Some(now);
        if !is_tmats {
            self.seen_non_tmats = true;
        }
        if let Some(archive) = self.raw_archive.as_mut() {
            archive.write_packet(packet)?;
        }
        self.handle_packet(stream, packet, metrics)
    }

    fn handle_packet(
        &mut self,
        stream: &StreamRun,
        packet: &[u8],
        metrics: &Metrics,
    ) -> anyhow::Result<()> {
        let preserve_invalid = stream.decode.preserve_invalid;
        for word in self.decoder.decode_packet(packet) {
            metrics.words.fetch_add(1, Ordering::Relaxed);
            let events = self.bm.push(word);
            let meta = EventMeta {
                source: &stream.source_name,
                aircraft_id: Some(&self.aircraft_id),
                flight_id: self.active_flight_id.as_deref(),
            };
            for ev in events {
                handle_event(&meta, ev, preserve_invalid, metrics, self.sink.as_mut())?;
            }
        }
        Ok(())
    }

    /// Finish the current flight and start fresh outputs and decoder state.
    fn rotate_flight(&mut self, stream: &StreamRun, metrics: &Metrics) -> anyhow::Result<()> {
        self.finish(stream, metrics)?;
        let seq = self.flight_seq + 1;
        let outputs = open_flight_outputs(stream, &self.aircraft_id, &self.start_utc, seq)?;
        self.flight_seq = seq;
        self.active_flight_id = outputs.flight_id;
        // Assigning drops (and so finalizes) the previous flight's outputs.
        self.sink = outputs.sink;
        self.raw_archive = outputs.raw_archive;
        self.decoder = Ch10PacketDecoder::new();
        self.bm = BusMonitor::new();
        self.seen_non_tmats = false;
        tracing::info!(
            aircraft = %self.aircraft_id,
            flight = ?self.active_flight_id,
            seq,
            "rotated to new flight"
        );
        Ok(())
    }

    fn finish(&mut self, stream: &StreamRun, metrics: &Metrics) -> anyhow::Result<()> {
        let Self {
            aircraft_id,
            active_flight_id,
            bm,
            sink,
            raw_archive,
            ..
        } = self;
        let meta = EventMeta {
            source: &stream.source_name,
            aircraft_id: Some(aircraft_id),
            flight_id: active_flight_id.as_deref(),
        };
        for ev in bm.flush() {
            handle_event(
                &meta,
                ev,
                stream.decode.preserve_invalid,
                metrics,
                sink.as_mut(),
            )?;
        }
        if let Some(archive) = raw_archive.as_mut() {
            archive.flush()?;
        }
        sink.flush().map_err(|e| anyhow::anyhow!(e))
    }
}

/// Map a datagram source to an aircraft identifier.
pub(crate) fn resolve_aircraft_id(
    id: &SourceStreamId<SocketAddr>,
    adapter: &AdapterConfig,
    fallback: Option<&str>,
) -> String {
    if let Some(sid) = id.src_id
        && let Some(mapped) = adapter.src_id_map.get(&sid.to_string())
    {
        return mapped.clone();
    }
    if let Some(mapped) = adapter
        .src_id_map
        .get(&id.peer.ip().to_string())
        .or_else(|| adapter.src_id_map.get(&id.peer.to_string()))
    {
        return mapped.clone();
    }
    if let Some(sid) = id.src_id {
        return format!("src-{sid}");
    }
    if let Some(f) = fallback {
        return f.to_string();
    }
    sanitize_partition_value(&id.peer.to_string())
}

/// Live Chapter 10 over UDP: demultiplex datagrams per source, and decode,
/// validate and offload each aircraft in isolation.
pub(crate) async fn run_udp(
    stream: &StreamRun,
    metrics: &Metrics,
    shutdown: &AtomicBool,
) -> anyhow::Result<()> {
    const TICK: Duration = Duration::from_millis(50);

    let bind = stream
        .adapter
        .bind
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("adapter.bind is required for type = \"ch10-udp\""))?;
    SinkKind::parse(&stream.offload.sink).ensure_available()?;
    let socket = UdpSocket::bind(bind).await?;
    let idle_timeout = stream.adapter.idle_timeout_ms.map(Duration::from_millis);
    let flush_interval = Duration::from_millis(stream.offload.flush_interval_ms);

    let mut reassembler = MultiSourceReassembler::<SocketAddr>::new();
    let mut pipelines: BTreeMap<SourceStreamId<SocketAddr>, UdpAircraftPipeline> = BTreeMap::new();
    let mut claimed: BTreeMap<String, SourceStreamId<SocketAddr>> = BTreeMap::new();
    let mut buf = vec![0u8; 65_535];
    let started = Instant::now();
    let mut last_rx: Option<Instant> = None;
    let mut last_flush = Instant::now();
    tracing::info!(stream = %stream.name, local = %socket.local_addr()?, "ch10-udp listening");

    let mut outcome = Ok(());
    while !shutdown.load(Ordering::Relaxed) {
        if let Some(limit) = idle_timeout
            && last_rx.unwrap_or(started).elapsed() >= limit
        {
            tracing::info!(stream = %stream.name, "ch10-udp idle timeout reached");
            break;
        }
        match tokio::time::timeout(TICK, socket.recv_from(&mut buf)).await {
            Ok(Ok((len, peer))) => {
                last_rx = Some(Instant::now());
                if let Err(e) = reassembler.push_datagram(peer, &buf[..len]) {
                    tracing::warn!(%peer, error = %e, "dropping malformed ch10 datagram");
                }
                let packets: Vec<_> = reassembler.drain().collect();
                for (id, packet) in packets {
                    if !pipelines.contains_key(&id) {
                        match open_udp_pipeline(stream, &id, &mut claimed) {
                            Ok(pipeline) => {
                                pipelines.insert(id.clone(), pipeline);
                            }
                            Err(e) => {
                                outcome = Err(e);
                                break;
                            }
                        }
                    }
                    if let Some(pipeline) = pipelines.get_mut(&id)
                        && let Err(e) =
                            pipeline.process_packet(stream, &packet, Instant::now(), metrics)
                    {
                        outcome = Err(e);
                        break;
                    }
                }
                if outcome.is_err() {
                    break;
                }
            }
            Ok(Err(e)) => {
                outcome = Err(e.into());
                break;
            }
            Err(_elapsed) => {}
        }
        if flush_due(flush_interval, last_flush.elapsed()) {
            for pipeline in pipelines.values_mut() {
                let flushed = pipeline
                    .raw_archive
                    .as_mut()
                    .map_or(Ok(()), RawCh10Archive::flush)
                    .and(pipeline.sink.flush().map_err(|e| anyhow::anyhow!(e)));
                if let Err(e) = flushed {
                    outcome = Err(e);
                }
            }
            last_flush = Instant::now();
            if outcome.is_err() {
                break;
            }
        }
    }

    // Always flush trailing messages and finalize every sink, even after an
    // error, so already-captured data is not lost.
    for pipeline in pipelines.values_mut() {
        if let Err(e) = pipeline.finish(stream, metrics) {
            outcome = outcome.and(Err(e));
        }
    }
    tracing::info!(
        stream = %stream.name,
        aircraft = pipelines.len(),
        metrics = %metrics.snapshot(),
        "ch10-udp stopped"
    );
    outcome
}

/// Create the isolated pipeline for a newly seen UDP source.
pub(crate) fn open_udp_pipeline(
    stream: &StreamRun,
    id: &SourceStreamId<SocketAddr>,
    claimed: &mut BTreeMap<String, SourceStreamId<SocketAddr>>,
) -> anyhow::Result<UdpAircraftPipeline> {
    let mut aircraft_id =
        resolve_aircraft_id(id, &stream.adapter, stream.fallback_aircraft_id.as_deref());
    if claimed.get(&aircraft_id).is_some_and(|owner| owner != id) {
        let unique = format!(
            "{aircraft_id}-{}",
            sanitize_partition_value(&id.peer.to_string())
        );
        tracing::warn!(
            aircraft = %aircraft_id,
            using = %unique,
            "aircraft id already used by another source; disambiguating output"
        );
        aircraft_id = unique;
    }
    claimed.insert(aircraft_id.clone(), id.clone());
    let start_utc = utc_flight_id_now();
    let outputs = open_flight_outputs(stream, &aircraft_id, &start_utc, 1)?;
    tracing::info!(peer = %id.peer, src_id = ?id.src_id, aircraft = %aircraft_id, "new ch10-udp source");
    Ok(UdpAircraftPipeline {
        aircraft_id,
        flight_seq: 1,
        start_utc,
        active_flight_id: outputs.flight_id,
        seen_non_tmats: false,
        last_packet_at: None,
        decoder: Ch10PacketDecoder::new(),
        bm: BusMonitor::new(),
        sink: outputs.sink,
        raw_archive: outputs.raw_archive,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn udp_id(peer: &str, src_id: Option<u16>) -> SourceStreamId<SocketAddr> {
        SourceStreamId {
            peer: peer.parse().unwrap(),
            src_id,
        }
    }

    #[test]
    fn aircraft_resolution_prefers_src_id_map_then_peer_then_fallbacks() {
        let mut adapter = AdapterConfig::default();
        adapter.src_id_map.insert("1".into(), "tail-687".into());
        adapter
            .src_id_map
            .insert("10.0.0.7".into(), "tail-700".into());
        adapter
            .src_id_map
            .insert("10.0.0.8:5000".into(), "tail-800".into());

        let by_src = udp_id("10.0.0.7:4000", Some(1));
        assert_eq!(
            resolve_aircraft_id(&by_src, &adapter, Some("fb")),
            "tail-687"
        );
        let by_ip = udp_id("10.0.0.7:4000", None);
        assert_eq!(resolve_aircraft_id(&by_ip, &adapter, None), "tail-700");
        let by_peer = udp_id("10.0.0.8:5000", None);
        assert_eq!(resolve_aircraft_id(&by_peer, &adapter, None), "tail-800");
        let unmapped_src = udp_id("10.0.0.9:1", Some(9));
        assert_eq!(
            resolve_aircraft_id(&unmapped_src, &adapter, Some("fb")),
            "src-9"
        );
        let unmapped = udp_id("10.0.0.9:1", None);
        assert_eq!(resolve_aircraft_id(&unmapped, &adapter, Some("fb")), "fb");
        assert_eq!(resolve_aircraft_id(&unmapped, &adapter, None), "10.0.0.9_1");
    }
}
