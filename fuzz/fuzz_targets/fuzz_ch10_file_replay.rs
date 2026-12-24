//! Fuzz target for whole-recording reading and replay (§10.6.2).
//!
//! Treats the input as a `.ch10` recording and runs it through [`Ch10File`]
//! (scan, 1553 message extraction, recording-index bodies) and the
//! [`Ch10ReplayAdapter`], under both checksum policies.

#![no_main]

use irig106::index::{RecordingIndex, is_recording_index};
use irig106::{Ch10File, ChecksumPolicy};
use libfuzzer_sys::fuzz_target;
use milstd1553_io::{BusAdapter, BusCapture, Ch10ReplayAdapter};

fn read_file(file: &Ch10File<'_>) {
    let _ = file.scan().rtc_span();
    let _ = file.messages_1553();
    for packet in file.packets() {
        if is_recording_index(packet.header().data_type) {
            let _ = RecordingIndex::parse(packet.body());
        }
    }
}

fn drain(mut adapter: Ch10ReplayAdapter) {
    adapter.open().expect("replay adapter opens");
    // Bounded: the queued words all come from the input.
    while let Ok(Some(word)) = adapter.next_word() {
        let _ = word;
    }
    adapter.close().expect("replay adapter closes");
}

fuzz_target!(|data: &[u8]| {
    read_file(&Ch10File::new(data));
    if let Ok(adapter) = Ch10ReplayAdapter::from_bytes("fuzz", data) {
        drain(adapter);
    }

    // Lenient mode gets past the checksums, which random input rarely satisfies.
    read_file(&Ch10File::with_policy(data, ChecksumPolicy::Lenient));
    if let Ok(adapter) =
        Ch10ReplayAdapter::from_bytes_with("fuzz", data, ChecksumPolicy::Lenient)
    {
        drain(adapter);
    }
});
