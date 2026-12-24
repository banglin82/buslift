//! Demonstrates breaking a single imported capture out into isolated streams.
//!
//! Imports the public-dataset samples, normalizes them, then fans the events
//! out with a [`RouterSink`] keyed by RT address and, separately, isolates one
//! RT with a [`FilterSink`]. Run with:
//!
//! ```text
//! cargo run -p milstd1553-sim --example route_streams
//! ```

use milstd1553_offload::{FilterSink, MemorySink, NormalizedEvent, RouterSink, Sink, StreamKey};
use milstd1553_sim::import::{
    ImportError, ImportedMessage, bgu::parse_bgu_csv, isot::parse_isot_csv,
};
use milstd1553_validate::validate_message;

const ISOT: &str = include_str!("../../../testdata/isot/sample.csv");
const BGU: &str = include_str!("../../../testdata/bgu/sample.csv");

fn events(
    source: &str,
    csv: &str,
    parse: fn(&str) -> Result<Vec<ImportedMessage>, ImportError>,
) -> Vec<NormalizedEvent> {
    parse(csv)
        .expect("parse sample")
        .iter()
        .map(|im| {
            let report = validate_message(&im.message.message);
            NormalizedEvent::from_message(source, &im.message, &report)
        })
        .collect()
}

fn main() {
    let mut all = events("isot", ISOT, parse_isot_csv);
    all.extend(events("bgu", BGU, parse_bgu_csv));
    println!(
        "imported {} events from public-dataset samples\n",
        all.len()
    );

    // 1) Fan out into one isolated stream per RT address.
    let mut router = RouterSink::by(StreamKey::RtAddress, |_key: &str| Ok(MemorySink::new()));
    for ev in &all {
        router.send(ev).expect("route");
    }
    router.flush().expect("flush");
    println!(
        "broke capture into {} per-RT streams:",
        router.route_count()
    );
    for key in router.route_keys() {
        let count = router.route(key).map_or(0, |s| s.events.len());
        println!("  RT {key:>2}: {count} event(s)");
    }

    // 2) Isolate a single RT with a predicate filter.
    let target = all.first().map_or(0, |e| e.rt_address);
    let mut only_rt = FilterSink::new(MemorySink::new(), move |e: &NormalizedEvent| {
        e.rt_address == target
    });
    for ev in &all {
        only_rt.send(ev).expect("filter");
    }
    let kept = only_rt.into_inner().events.len();
    println!(
        "\nfilter for RT {target} kept {kept} of {} events",
        all.len()
    );
}
