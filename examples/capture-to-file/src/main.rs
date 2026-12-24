//! Replay a deterministic capture through the bus monitor and offload the
//! reconstructed messages to a JSONL file.
//!
//! Run with: `cargo run -p example-capture-to-file -- out.jsonl`

use std::fs::File;
use std::io::BufWriter;

use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_core::BusId;
use milstd1553_offload::{JsonlSink, NormalizedEvent, Sink};

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "out.jsonl".to_string());

    // A deterministic BC-to-RT transfer: RT 3, subaddress 1, two data words.
    let capture = milstd1553_sim::fixtures::bc_to_rt(3, 1, &[0xAAAA, 0xBBBB], BusId::A);

    let mut bm = BusMonitor::new();
    let mut sink = JsonlSink::new(BufWriter::new(File::create(&path)?));
    let mut offloaded = 0u64;

    for word in capture {
        for ev in bm.push(word) {
            if let BmEvent::MessageObserved {
                message,
                validation,
            } = ev
            {
                let event = NormalizedEvent::from_message("example", &message, &validation);
                sink.send(&event).map_err(|e| anyhow::anyhow!(e))?;
                offloaded += 1;
            }
        }
    }

    sink.flush().map_err(|e| anyhow::anyhow!(e))?;
    println!("wrote {offloaded} normalized event(s) to {path}");
    Ok(())
}
