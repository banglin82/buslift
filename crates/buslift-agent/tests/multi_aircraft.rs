//! Multi-aircraft stream separation through the real agent binary: concurrent
//! `[[streams]]` and a live `ch10-udp` receiver demultiplexing interleaved
//! aircraft, both writing Hive-partitioned Parquet.

#![cfg(feature = "parquet")]

use std::fmt::Write as _;
use std::net::UdpSocket;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use arrow_array::cast::AsArray;
use arrow_array::types::UInt16Type;
use arrow_array::{Array, RecordBatch};
use irig106::ms1553::{BlockStatusWord, Ms1553Message};
use irig106::stream::{F3_HEADER_LEN, UdpTransferHeader};
use irig106::{AbsoluteTime, Ch10Writer};
use milstd1553_codec::{encode_command, encode_data, encode_status};
use milstd1553_core::{DataWord, RemoteTerminalAddress, StatusWord};

mod common;
use common::{
    command, free_udp_port, read_parquet, replay_capture, rt_addresses, run_agent_ok,
    start_udp_agent, wait_for_exit,
};

fn column_strings(batches: &[RecordBatch], name: &str) -> Vec<Option<String>> {
    batches
        .iter()
        .flat_map(|b| {
            let col = b.column_by_name(name).unwrap().as_string::<i32>();
            col.iter().map(|v| v.map(str::to_owned)).collect::<Vec<_>>()
        })
        .collect()
}

fn data_words(batches: &[RecordBatch]) -> Vec<Vec<u16>> {
    batches
        .iter()
        .flat_map(|b| {
            let list = b.column_by_name("data").unwrap().as_list::<i32>();
            (0..list.len())
                .map(|i| list.value(i).as_primitive::<UInt16Type>().values().to_vec())
                .collect::<Vec<_>>()
        })
        .collect()
}

fn assert_tagged(batches: &[RecordBatch], aircraft: &str, flight: Option<&str>, rows: usize) {
    let aircraft_col = column_strings(batches, "aircraft_id");
    assert_eq!(aircraft_col.len(), rows);
    assert!(aircraft_col.iter().all(|v| v.as_deref() == Some(aircraft)));
    let flight_col = column_strings(batches, "flight_id");
    assert!(flight_col.iter().all(|v| v.as_deref() == flight));
}

#[test]
fn concurrent_streams_write_isolated_hive_partitions() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let mut config = String::from(
        "[agent]\nname = \"fleet\"\npassive_only = true\n\
         [offload]\nsink = \"parquet\"\nsplit_by = \"rt\"\nbatch_size = 2\n\
         flush_interval_ms = 100\n",
    );
    writeln!(config, "split_dir = {:?}", out.to_str().unwrap()).unwrap();
    for (tail, flight, values) in [
        ("tail-687", "sortie-01", &[0x1111u16, 0x1112][..]),
        ("tail-688", "sortie-02", &[0x2222][..]),
    ] {
        let replay = dir.path().join(format!("{tail}.jsonl"));
        std::fs::write(&replay, replay_capture(values)).unwrap();
        write!(
            config,
            "[[streams]]\nname = {tail:?}\naircraft_id = {tail:?}\nflight_id = {flight:?}\n\
             type = \"replay\"\nchannel = \"A\"\npath = {:?}\n",
            replay.to_str().unwrap()
        )
        .unwrap();
    }
    let config_path = dir.path().join("agent.toml");
    std::fs::write(&config_path, config).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_buslift-agent"))
        .arg(&config_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "agent failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let first = read_parquet(
        &out.join("aircraft_id=tail-687/flight_id=sortie-01/rt_address=3/events.parquet"),
    );
    assert_eq!(rt_addresses(&first), [3, 3]);
    assert_eq!(data_words(&first), [vec![0x1111], vec![0x1112]]);
    assert_tagged(&first, "tail-687", Some("sortie-01"), 2);

    let second = read_parquet(
        &out.join("aircraft_id=tail-688/flight_id=sortie-02/rt_address=3/events.parquet"),
    );
    assert_eq!(data_words(&second), [vec![0x2222]]);
    assert_tagged(&second, "tail-688", Some("sortie-02"), 1);

    // Nothing leaks across aircraft: exactly the two partitions exist.
    let mut tails: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    tails.sort();
    assert_eq!(tails, ["aircraft_id=tail-687", "aircraft_id=tail-688"]);
}

/// Chapter 10 packets of one aircraft: TMATS, a time packet, then one 1553
/// packet per `value` (all on channel `0x0220`, RT 3).
fn ch10_packets(values: &[u16]) -> Vec<Vec<u8>> {
    let channel = 0x0220;
    let addr = RemoteTerminalAddress::new(3).unwrap();
    let mut writer = Ch10Writer::new();
    writer.push_tmats(channel, 0, "G\\106:11;\r\n");
    writer.push_time_packet(channel, 0, AbsoluteTime::from_nanos(0));
    for (i, value) in values.iter().enumerate() {
        let rtc = u64::try_from(i).unwrap();
        let message = Ms1553Message {
            ipts: rtc,
            block_status: BlockStatusWord::build(false, false, false),
            gap_times: 0,
            words: vec![
                encode_command(&command(3)),
                encode_data(DataWord::new(*value)),
                encode_status(&StatusWord::nominal(addr)),
            ],
        };
        writer.push_ms1553_packet(
            channel,
            rtc,
            std::slice::from_ref(&message),
            Some(AbsoluteTime::from_nanos(i128::from(rtc) * 1_000_000)),
        );
    }
    let bytes = writer.into_bytes();
    let mut packets = Vec::new();
    let mut rest = bytes.as_slice();
    while rest.len() >= 8 {
        let len = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        packets.push(rest[..len].to_vec());
        rest = &rest[len..];
    }
    packets
}

fn format3_datagram(src_id: u16, seq: u32, packet: &[u8]) -> Vec<u8> {
    let mut datagram = Vec::new();
    UdpTransferHeader::Format3 {
        src_id_len: 2,
        pkt_start_offset: u16::try_from(F3_HEADER_LEN).unwrap(),
        datagram_seq: seq,
        src_id,
    }
    .encode(&mut datagram);
    datagram.extend_from_slice(packet);
    datagram
}

#[test]
fn live_ch10_udp_demultiplexes_interleaved_aircraft() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let port = free_udp_port();
    let config_path = dir.path().join("agent.toml");
    std::fs::write(
        &config_path,
        format!(
            "[agent]\nname = \"ground-station\"\npassive_only = true\n\
             [adapter]\ntype = \"ch10-udp\"\nchannel = \"A\"\nbind = \"127.0.0.1:{port}\"\n\
             idle_timeout_ms = 300\n\
             src_id_map = {{ \"1\" = \"tail-687\", \"2\" = \"tail-688\" }}\n\
             [offload]\nsink = \"parquet\"\nbatch_size = 2\nflush_interval_ms = 100\n\
             split_dir = {:?}\n",
            out.to_str().unwrap()
        ),
    )
    .unwrap();

    let mut child = start_udp_agent(&config_path);

    let streams = [
        (1u16, ch10_packets(&[0x1001, 0x1002, 0x1003])),
        (2u16, ch10_packets(&[0x2001, 0x2002])),
    ];
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let target = format!("127.0.0.1:{port}");
    let longest = streams.iter().map(|(_, p)| p.len()).max().unwrap();
    let mut seq = 0u32;
    for i in 0..longest {
        for (src_id, packets) in &streams {
            if let Some(packet) = packets.get(i) {
                seq += 1;
                socket
                    .send_to(&format3_datagram(*src_id, seq, packet), &target)
                    .unwrap();
            }
        }
    }

    wait_for_exit(&mut child);

    let first = read_parquet(&out.join("aircraft_id=tail-687/events.parquet"));
    assert_eq!(
        data_words(&first),
        [vec![0x1001], vec![0x1002], vec![0x1003]]
    );
    assert_eq!(rt_addresses(&first), [3, 3, 3]);
    assert_tagged(&first, "tail-687", None, 3);

    let second = read_parquet(&out.join("aircraft_id=tail-688/events.parquet"));
    assert_eq!(data_words(&second), [vec![0x2001], vec![0x2002]]);
    assert_eq!(rt_addresses(&second), [3, 3]);
    assert_tagged(&second, "tail-688", None, 2);
}

fn read_ch10(path: &Path) -> (irig106::Ch10Report, Vec<Vec<u16>>) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let file = irig106::Ch10File::new(&bytes);
    let messages = file
        .messages_1553()
        .into_iter()
        .map(|m| m.message.words)
        .collect();
    (file.scan(), messages)
}

fn assert_single_message_recording(path: &Path, data_word: u16) {
    let (report, messages) = read_ch10(path);
    assert!(report.tmats_first, "{}", path.display());
    assert_eq!(report.ms1553_message_count, 1, "{}", path.display());
    assert_eq!(messages.len(), 1);
    assert!(
        messages[0].contains(&data_word),
        "{}: {:#06x} not in {:x?}",
        path.display(),
        data_word,
        messages[0]
    );
}

/// Write a config with three flights over two aircraft as `[[streams]]`.
fn flights_config(dir: &Path, offload: &str) -> std::path::PathBuf {
    let mut config =
        format!("[agent]\nname = \"fleet\"\npassive_only = true\n[offload]\n{offload}\n");
    for (name, tail, flight, value) in [
        ("a", "tail-687", "sortie-01", 0x1111u16),
        ("b", "tail-687", "sortie-02", 0x1122),
        ("c", "tail-688", "sortie-01", 0x2222),
    ] {
        let replay = dir.join(format!("{name}.jsonl"));
        std::fs::write(&replay, replay_capture(&[value])).unwrap();
        write!(
            config,
            "[[streams]]\nname = {name:?}\naircraft_id = {tail:?}\nflight_id = {flight:?}\n\
             type = \"replay\"\nchannel = \"A\"\npath = {:?}\n",
            replay.to_str().unwrap()
        )
        .unwrap();
    }
    let path = dir.join("agent.toml");
    std::fs::write(&path, config).unwrap();
    path
}

const FLIGHTS: [(&str, &str, u16); 3] = [
    ("tail-687", "sortie-01", 0x1111),
    ("tail-687", "sortie-02", 0x1122),
    ("tail-688", "sortie-01", 0x2222),
];

#[test]
fn concurrent_streams_write_separate_ch10_file_per_flight() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let config = flights_config(
        dir.path(),
        &format!(
            "sink = \"ch10\"\nbatch_size = 2\nflush_interval_ms = 100\nsplit_dir = {:?}",
            out.to_str().unwrap()
        ),
    );
    run_agent_ok(&config);
    for (tail, flight, value) in FLIGHTS {
        assert_single_message_recording(
            &out.join(format!(
                "aircraft_id={tail}/flight_id={flight}/recording.ch10"
            )),
            value,
        );
    }
}

#[test]
fn parquet_sink_with_ch10_archive_dir_writes_both() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let archive = dir.path().join("archive");
    let config = flights_config(
        dir.path(),
        &format!(
            "sink = \"parquet\"\nsplit_dir = {:?}\nch10_archive_dir = {:?}\nbatch_size = 2\nflush_interval_ms = 100",
            out.to_str().unwrap(),
            archive.to_str().unwrap()
        ),
    );
    run_agent_ok(&config);
    for (tail, flight, value) in FLIGHTS {
        let partition = format!("aircraft_id={tail}/flight_id={flight}");
        let batches = read_parquet(&out.join(&partition).join("events.parquet"));
        assert_eq!(data_words(&batches), [vec![value]]);
        assert_tagged(&batches, tail, Some(flight), 1);
        assert_single_message_recording(&archive.join(&partition).join("recording.ch10"), value);
    }
}

fn send_flight(socket: &UdpSocket, port: u16, seq: &mut u32, packets: &[Vec<u8>]) {
    for packet in packets {
        *seq += 1;
        socket
            .send_to(
                &format3_datagram(1, *seq, packet),
                format!("127.0.0.1:{port}"),
            )
            .unwrap();
    }
}

#[test]
fn live_ch10_udp_rotates_ch10_file_on_new_tmats() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let archive = dir.path().join("archive");
    let port = free_udp_port();
    let config_path = dir.path().join("agent.toml");
    std::fs::write(
        &config_path,
        format!(
            "[agent]\nname = \"gs\"\npassive_only = true\nflight_id = \"sortie\"\n\
             [adapter]\ntype = \"ch10-udp\"\nchannel = \"A\"\nbind = \"127.0.0.1:{port}\"\n\
             idle_timeout_ms = 300\nsrc_id_map = {{ \"1\" = \"tail-687\" }}\n\
             [offload]\nsink = \"parquet\"\nbatch_size = 2\nflush_interval_ms = 100\n\
             split_dir = {:?}\nch10_archive_dir = {:?}\n",
            out.to_str().unwrap(),
            archive.to_str().unwrap()
        ),
    )
    .unwrap();
    let mut child = start_udp_agent(&config_path);

    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut seq = 0;
    send_flight(&socket, port, &mut seq, &ch10_packets(&[0xA001]));
    send_flight(&socket, port, &mut seq, &ch10_packets(&[0xB002]));
    wait_for_exit(&mut child);

    for (flight, value) in [("sortie", 0xA001u16), ("sortie-002", 0xB002)] {
        let partition = format!("aircraft_id=tail-687/flight_id={flight}");
        assert_single_message_recording(&archive.join(&partition).join("recording.ch10"), value);
        let batches = read_parquet(&out.join(&partition).join("events.parquet"));
        assert_eq!(data_words(&batches), [vec![value]]);
        assert_tagged(&batches, "tail-687", Some(flight), 1);
    }
}

#[test]
fn live_ch10_udp_rotates_ch10_file_on_flight_gap() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let port = free_udp_port();
    let config_path = dir.path().join("agent.toml");
    std::fs::write(
        &config_path,
        format!(
            "[agent]\nname = \"gs\"\npassive_only = true\nflight_id = \"gap\"\n\
             [adapter]\ntype = \"ch10-udp\"\nchannel = \"A\"\nbind = \"127.0.0.1:{port}\"\n\
             idle_timeout_ms = 400\nflight_gap_ms = 120\nrotate_on_tmats = false\n\
             src_id_map = {{ \"1\" = \"tail-687\" }}\n\
             [offload]\nsink = \"ch10\"\nbatch_size = 2\nflush_interval_ms = 100\nsplit_dir = {:?}\n",
            out.to_str().unwrap()
        ),
    )
    .unwrap();
    let mut child = start_udp_agent(&config_path);

    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut seq = 0;
    send_flight(&socket, port, &mut seq, &ch10_packets(&[0xC001]));
    std::thread::sleep(Duration::from_millis(180));
    send_flight(&socket, port, &mut seq, &ch10_packets(&[0xD002]));
    wait_for_exit(&mut child);

    for (flight, value) in [("gap", 0xC001u16), ("gap-002", 0xD002)] {
        assert_single_message_recording(
            &out.join(format!(
                "aircraft_id=tail-687/flight_id={flight}/recording.ch10"
            )),
            value,
        );
    }
}
