//! End-to-end test of stream break-out: a replay capture with two RTs is run
//! through the real agent binary with `offload.split_by = "rt"`, and we assert
//! the capture is isolated into one JSONL file per RT address.

use std::io::Write;

use milstd1553_codec::{raw_from_command, raw_from_data, raw_from_status};
use milstd1553_core::{
    BusId, CommandWord, DataWord, RemoteTerminalAddress, StatusWord, Subaddress, Timestamp,
    TimestampedWord, TransmitReceive,
};

/// One BC-to-RT transfer (receive command, one data word, status) for `rt`,
/// as the timestamped words a passive monitor would observe (§4.3.3.6.1).
fn bc_to_rt_words(rt: u8, base_ns: u64) -> Vec<TimestampedWord> {
    let addr = RemoteTerminalAddress::new(rt).unwrap();
    let cmd = CommandWord::new(
        addr,
        TransmitReceive::Receive,
        Subaddress::new(12).unwrap(),
        1,
    )
    .unwrap();
    let status = StatusWord::nominal(addr);
    vec![
        TimestampedWord::new(
            raw_from_command(&cmd),
            Timestamp::from_nanos(base_ns),
            BusId::A,
        ),
        TimestampedWord::new(
            raw_from_data(DataWord::new(0xABCD)),
            Timestamp::from_nanos(base_ns + 20_000),
            BusId::A,
        ),
        TimestampedWord::new(
            raw_from_status(&status),
            Timestamp::from_nanos(base_ns + 46_000),
            BusId::A,
        ),
    ]
}

#[test]
fn agent_splits_capture_into_per_rt_streams() {
    // Replay file: two complete BC-to-RT messages, one to RT 3 and one to RT 5.
    let mut words = bc_to_rt_words(3, 0);
    words.extend(bc_to_rt_words(5, 1_000_000));
    let jsonl: String = words
        .iter()
        .map(|w| serde_json::to_string(w).unwrap())
        .collect::<Vec<_>>()
        .join("\n");

    let dir = tempfile::tempdir().unwrap();
    let replay_path = dir.path().join("capture.jsonl");
    std::fs::write(&replay_path, jsonl).unwrap();
    let streams_dir = dir.path().join("streams");

    let mut cfg = tempfile::NamedTempFile::new().unwrap();
    write!(
        cfg,
        "[agent]\nname = \"split-test\"\npassive_only = true\n\
         [adapter]\ntype = \"replay\"\nchannel = \"A\"\npath = {replay:?}\n\
         [offload]\nsink = \"jsonl\"\nbatch_size = 10\nflush_interval_ms = 100\n\
         split_by = \"rt\"\nsplit_dir = {streams:?}\n",
        replay = replay_path.to_str().unwrap(),
        streams = streams_dir.to_str().unwrap(),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_buslift-agent");
    let out = std::process::Command::new(bin)
        .arg(cfg.path())
        .output()
        .expect("run agent");
    assert!(
        out.status.success(),
        "agent exited with failure: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Each RT's traffic lands in its own isolated file; the other RT's events
    // are absent from it.
    let rt3 = std::fs::read_to_string(streams_dir.join("3.jsonl")).expect("3.jsonl exists");
    let rt5 = std::fs::read_to_string(streams_dir.join("5.jsonl")).expect("5.jsonl exists");
    assert_eq!(rt3.lines().count(), 1);
    assert_eq!(rt5.lines().count(), 1);
    assert!(rt3.contains("\"rt_address\":3"));
    assert!(!rt3.contains("\"rt_address\":5"));
    assert!(rt5.contains("\"rt_address\":5"));
    assert!(!rt5.contains("\"rt_address\":3"));
}
