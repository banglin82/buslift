//! End-to-end replay tests: `import → normalize → decode/validate → offload`.
//!
//! Each public-dataset sample is imported, every reconstructed message is
//! validated and normalized into a [`NormalizedEvent`], and the events are
//! pushed through an offload [`Sink`] (here an in-memory sink). This exercises
//! the same path the agent uses for live capture, proving the importers slot
//! into the existing pipeline. Public CSV samples remain message-level
//! fixtures; the Chapter 10 sample additionally round-trips on-the-wire words.

use milstd1553_offload::{MemorySink, NormalizedEvent, Sink};
use milstd1553_sim::import::{
    ImportedMessage, bgu::parse_bgu_csv, ch10::parse_ch10_1553_format1, isot::parse_isot_csv,
};
use milstd1553_validate::validate_message;

const ISOT: &str = include_str!("../../../testdata/isot/sample.csv");
const BGU: &str = include_str!("../../../testdata/bgu/sample.csv");
const CH10: &[u8] = include_bytes!("../../../testdata/ch10/sample.c10");

/// Drive imported messages through normalize → validate → offload sink.
fn replay(source: &str, imported: &[ImportedMessage], sink: &mut dyn Sink) -> usize {
    for im in imported {
        let report = validate_message(&im.message.message);
        let event = NormalizedEvent::from_message(source, &im.message, &report);
        sink.send(&event).expect("memory sink send");
    }
    sink.flush().expect("flush");
    imported.len()
}

#[test]
fn isot_replays_to_offload_sink() {
    let imported = parse_isot_csv(ISOT).expect("ISOT parse");
    let mut sink = MemorySink::new();
    let n = replay("isot", &imported, &mut sink);

    assert_eq!(sink.events.len(), n);
    // Raw words are preserved through the pipeline (never discarded).
    assert!(sink.events.iter().all(|e| !e.raw_words.is_empty()));
    // First event is the BC-to-RT transfer to RT 3.
    assert_eq!(sink.events[0].message_type, "bc_to_rt");
    assert_eq!(sink.events[0].rt_address, 3);
    assert!(sink.events[0].validation.valid);
    // Every event serializes to a JSON line.
    for e in &sink.events {
        assert!(e.to_json_line().is_ok());
    }
}

#[test]
fn bgu_replays_to_offload_sink() {
    let imported = parse_bgu_csv(BGU).expect("BGU parse");
    let mut sink = MemorySink::new();
    let n = replay("bgu", &imported, &mut sink);

    assert_eq!(sink.events.len(), n);
    assert_eq!(sink.events.len(), 3);
    assert!(sink.events.iter().all(|e| e.validation.valid));
}

#[test]
fn ch10_replays_to_offload_sink() {
    let imported = parse_ch10_1553_format1(CH10).expect("Ch10 parse");
    let mut sink = MemorySink::new();
    let n = replay("ch10", &imported, &mut sink);

    assert_eq!(sink.events.len(), n);
    assert_eq!(sink.events.len(), 4);
    // The RT-to-RT transfer survives the round trip with both command words'
    // worth of words on the wire (recv-cmd, xmit-cmd, xmit-status, data,
    // recv-status = 5 words).
    let rt_rt = sink
        .events
        .iter()
        .find(|e| e.message_type == "rt_to_rt")
        .expect("rt_to_rt event");
    assert_eq!(rt_rt.raw_words.len(), 5);
}
