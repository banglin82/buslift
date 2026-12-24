//! Offload behaviour of the real agent binary over a replay capture that holds
//! one complete message followed by a truncated one.

use std::io::Write;

use milstd1553_codec::{raw_from_command, raw_from_data, raw_from_status};
use milstd1553_core::{
    BusId, CommandWord, DataWord, RemoteTerminalAddress, StatusWord, Subaddress, Timestamp,
    TimestampedWord, TransmitReceive,
};

fn capture_with_truncated_tail() -> String {
    let addr = RemoteTerminalAddress::new(3).unwrap();
    let command = |count| {
        let subaddress = Subaddress::new(1).unwrap();
        raw_from_command(
            &CommandWord::new(addr, TransmitReceive::Receive, subaddress, count).unwrap(),
        )
    };
    [
        (command(1), 0),
        (raw_from_data(DataWord::new(0x1111)), 20_000),
        (raw_from_status(&StatusWord::nominal(addr)), 46_000),
        (command(2), 1_000_000),
        (raw_from_data(DataWord::new(0x2222)), 1_020_000),
    ]
    .into_iter()
    .map(|(word, ns)| {
        let word = TimestampedWord::new(word, Timestamp::from_nanos(ns), BusId::A);
        serde_json::to_string(&word).unwrap()
    })
    .collect::<Vec<_>>()
    .join("\n")
}

/// Run the agent over the capture and return the offloaded JSON lines.
fn offload(preserve_invalid: bool, batch_size: usize) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let replay = dir.path().join("capture.jsonl");
    std::fs::write(&replay, capture_with_truncated_tail()).unwrap();

    let mut config = tempfile::NamedTempFile::new().unwrap();
    write!(
        config,
        "[agent]\nname = \"offload-test\"\npassive_only = true\n\
         [adapter]\ntype = \"replay\"\nchannel = \"A\"\npath = {replay:?}\n\
         [decode]\nvalidate = true\npreserve_invalid = {preserve_invalid}\n\
         [offload]\nsink = \"jsonl\"\nbatch_size = {batch_size}\nflush_interval_ms = 100\n",
        replay = replay.to_str().unwrap(),
    )
    .unwrap();

    let out = std::process::Command::new(env!("CARGO_BIN_EXE_buslift-agent"))
        .arg(config.path())
        .output()
        .expect("run agent");
    assert!(
        out.status.success(),
        "agent failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn trailing_incomplete_message_is_offloaded_at_eof() {
    for batch_size in [1, 100] {
        let lines = offload(true, batch_size);
        assert_eq!(lines.len(), 2, "batch_size {batch_size}: {lines:?}");
        assert!(lines[0].contains("\"valid\":true"));
        assert!(lines[1].contains("\"rule\":\"MessageFormat\""));
    }
}

#[test]
fn invalid_messages_are_dropped_when_not_preserved() {
    let lines = offload(false, 100);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("\"valid\":true"));
}
