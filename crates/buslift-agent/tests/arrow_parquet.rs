//! Columnar offload (Parquet / Arrow IPC) of the real agent binary over a
//! replay capture holding three complete messages (two for RT 3, one for RT 5).

#![cfg(feature = "parquet")]

use std::fs::File;
use std::io::Write;
use std::path::Path;

use arrow_array::RecordBatch;
use arrow_array::cast::AsArray;
use arrow_array::types::UInt64Type;
use milstd1553_codec::{raw_from_command, raw_from_data, raw_from_status};
use milstd1553_core::{
    BusId, CommandWord, DataWord, RemoteTerminalAddress, StatusWord, Subaddress, Timestamp,
    TimestampedWord, TransmitReceive,
};

mod common;
use common::{read_arrow, read_parquet, rt_addresses};

fn capture() -> String {
    let mut words = Vec::new();
    for (rt, start_ns, value) in [
        (3u8, 0u64, 0x1111u16),
        (5, 1_000_000, 0x2222),
        (3, 2_000_000, 0x3333),
    ] {
        let addr = RemoteTerminalAddress::new(rt).unwrap();
        let command = CommandWord::new(
            addr,
            TransmitReceive::Receive,
            Subaddress::new(1).unwrap(),
            1,
        )
        .unwrap();
        words.push((raw_from_command(&command), start_ns));
        words.push((raw_from_data(DataWord::new(value)), start_ns + 20_000));
        words.push((
            raw_from_status(&StatusWord::nominal(addr)),
            start_ns + 46_000,
        ));
    }
    words
        .into_iter()
        .map(|(word, ns)| {
            let word = TimestampedWord::new(word, Timestamp::from_nanos(ns), BusId::A);
            serde_json::to_string(&word).unwrap()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Run the agent with `offload_toml` appended under `[offload]`.
fn run_agent(dir: &Path, offload_toml: &str) -> std::process::Output {
    let replay = dir.join("capture.jsonl");
    std::fs::write(&replay, capture()).unwrap();
    let config_path = dir.join("agent.toml");
    let mut config = File::create(&config_path).unwrap();
    write!(
        config,
        "[agent]\nname = \"columnar-test\"\npassive_only = true\n\
         [adapter]\ntype = \"replay\"\nchannel = \"A\"\npath = {replay:?}\n\
         [decode]\nvalidate = true\npreserve_invalid = true\n\
         [offload]\nbatch_size = 2\nflush_interval_ms = 100\n{offload_toml}\n",
        replay = replay.to_str().unwrap(),
    )
    .unwrap();
    drop(config);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_buslift-agent"))
        .arg(&config_path)
        .output()
        .expect("run agent");
    assert!(
        out.status.success(),
        "agent failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn rows(batches: &[RecordBatch]) -> usize {
    batches.iter().map(RecordBatch::num_rows).sum()
}

#[test]
fn single_parquet_file() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("events.parquet");
    let stdout = run_agent(
        dir.path(),
        &format!("sink = \"parquet\"\npath = {:?}", out.to_str().unwrap()),
    )
    .stdout;
    assert!(stdout.is_empty(), "no JSONL expected on stdout");

    let batches = read_parquet(&out);
    assert_eq!(rows(&batches), 3);
    assert_eq!(rt_addresses(&batches), [3, 5, 3]);
    let batch = &batches[0];
    assert_eq!(batch.schema().fields().len(), 19);
    let ts = batch
        .column_by_name("timestamp_ns")
        .unwrap()
        .as_primitive::<UInt64Type>();
    assert_eq!(ts.value(0), 0);
    assert!(batch.column_by_name("valid").unwrap().as_boolean().value(0));
    assert_eq!(
        batch
            .column_by_name("source")
            .unwrap()
            .as_string::<i32>()
            .value(0),
        "columnar-test"
    );
}

#[test]
fn parquet_split_by_rt_writes_one_file_per_rt() {
    let dir = tempfile::tempdir().unwrap();
    let streams = dir.path().join("streams");
    run_agent(
        dir.path(),
        &format!(
            "sink = \"parquet\"\nsplit_by = \"rt\"\nsplit_dir = {:?}",
            streams.to_str().unwrap()
        ),
    );

    let rt3 = read_parquet(&streams.join("3.parquet"));
    let rt5 = read_parquet(&streams.join("5.parquet"));
    assert_eq!(rt_addresses(&rt3), [3, 3]);
    assert_eq!(rt_addresses(&rt5), [5]);
}

#[test]
fn single_arrow_file() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("events.arrow");
    run_agent(
        dir.path(),
        &format!("sink = \"arrow\"\npath = {:?}", out.to_str().unwrap()),
    );

    let batches = read_arrow(&out);
    assert_eq!(rows(&batches), 3);
    assert_eq!(rt_addresses(&batches), [3, 5, 3]);
    let data = batches[0].column_by_name("data").unwrap().as_list::<i32>();
    assert_eq!(
        data.value(0)
            .as_primitive::<arrow_array::types::UInt16Type>()
            .values(),
        &[0x1111]
    );
}

#[test]
fn parquet_without_path_or_split_fails_clearly() {
    let dir = tempfile::tempdir().unwrap();
    let replay = dir.path().join("capture.jsonl");
    std::fs::write(&replay, capture()).unwrap();
    let config_path = dir.path().join("agent.toml");
    std::fs::write(
        &config_path,
        format!(
            "[adapter]\ntype = \"replay\"\nchannel = \"A\"\npath = {:?}\n\
             [offload]\nsink = \"parquet\"\nbatch_size = 2\nflush_interval_ms = 100\n",
            replay.to_str().unwrap()
        ),
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_buslift-agent"))
        .arg(&config_path)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("offload.path"));
}
