//! Helpers shared by the agent integration tests. Each test binary compiles
//! this module separately and uses a subset of it.

#![allow(dead_code)]

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::net::UdpSocket;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use arrow_array::RecordBatch;
use arrow_array::cast::AsArray;
use arrow_array::types::UInt8Type;
use arrow_ipc::reader::FileReader;
use milstd1553_codec::{raw_from_command, raw_from_data, raw_from_status};
use milstd1553_core::{
    BusId, CommandWord, DataWord, RemoteTerminalAddress, StatusWord, Subaddress, Timestamp,
    TimestampedWord, TransmitReceive,
};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;

pub fn command(rt: u8) -> CommandWord {
    CommandWord::new(
        RemoteTerminalAddress::new(rt).unwrap(),
        TransmitReceive::Receive,
        Subaddress::new(1).unwrap(),
        1,
    )
    .unwrap()
}

/// A replay capture (JSONL) of BC-to-RT messages to RT 3 carrying `values`.
pub fn replay_capture(values: &[u16]) -> String {
    let addr = RemoteTerminalAddress::new(3).unwrap();
    let mut words = Vec::new();
    for (i, value) in values.iter().enumerate() {
        let base = u64::try_from(i).unwrap() * 1_000_000;
        words.push((raw_from_command(&command(3)), base));
        words.push((raw_from_data(DataWord::new(*value)), base + 20_000));
        words.push((raw_from_status(&StatusWord::nominal(addr)), base + 46_000));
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

pub fn read_parquet(path: &Path) -> Vec<RecordBatch> {
    ParquetRecordBatchReaderBuilder::try_new(File::open(path).unwrap_or_else(|e| {
        panic!("open {}: {e}", path.display());
    }))
    .unwrap()
    .build()
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

pub fn rt_addresses(batches: &[RecordBatch]) -> Vec<u8> {
    batches
        .iter()
        .flat_map(|b| {
            b.column_by_name("rt_address")
                .unwrap()
                .as_primitive::<UInt8Type>()
                .values()
                .to_vec()
        })
        .collect()
}

pub fn wait_for_exit(child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "agent exited with {status}");
            return;
        }
        assert!(Instant::now() < deadline, "agent did not exit in time");
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn run_agent_ok(config: &Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_buslift-agent"))
        .arg(config)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "agent failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Start the agent and wait until it reports it is listening.
pub fn start_udp_agent(config_path: &Path) -> Child {
    let mut child = Command::new(env!("CARGO_BIN_EXE_buslift-agent"))
        .arg(config_path)
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        assert!(
            stderr.read_line(&mut line).unwrap() > 0,
            "agent exited before listening"
        );
        if line.contains("listening") {
            break;
        }
    }
    // Keep draining so the agent never blocks on stderr, and surface its log
    // (shown by the harness when a test fails).
    std::thread::spawn(move || {
        for line in stderr.lines().map_while(Result::ok) {
            eprintln!("agent: {line}");
        }
    });
    child
}

pub fn free_udp_port() -> u16 {
    UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

pub fn read_arrow(path: &Path) -> Vec<RecordBatch> {
    FileReader::try_new(File::open(path).unwrap(), None)
        .unwrap()
        .map(Result::unwrap)
        .collect()
}
