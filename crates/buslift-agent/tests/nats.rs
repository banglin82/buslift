//! End to end: the agent binary streams a replay capture to a mock NATS server
//! while archiving it to a Chapter 10 recording. The ignored test does the same
//! against a live server.

#[path = "../../milstd1553-offload/tests/common/mock_nats.rs"]
mod mock_nats;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Output;
use std::time::Duration;

use futures_util::StreamExt;
use irig106::Ch10File;
use milstd1553_codec::{raw_from_command, raw_from_data, raw_from_status};
use milstd1553_core::{
    BusId, CommandWord, DataWord, RemoteTerminalAddress, StatusWord, Subaddress, Timestamp,
    TimestampedWord, TransmitReceive,
};
use milstd1553_offload::PayloadEncoding;
use mock_nats::MockNats;

/// Enough messages to overflow the publish queue, so capture has to wait.
const MESSAGES: u16 = 3000;

fn write_capture(path: &Path, messages: u16) {
    write_capture_for(path, messages, &[3]);
}

/// One BC-to-RT message per data word `0..messages`, taking `rts` in turn.
fn write_capture_for(path: &Path, messages: u16, rts: &[u8]) {
    let subaddress = Subaddress::new(1).unwrap();
    let lines: Vec<String> = (0..messages)
        .flat_map(|i| {
            let addr = RemoteTerminalAddress::new(rts[usize::from(i) % rts.len()]).unwrap();
            let command = CommandWord::new(addr, TransmitReceive::Receive, subaddress, 1).unwrap();
            let start = u64::from(i) * 200_000;
            [
                (raw_from_command(&command), start),
                (raw_from_data(DataWord::new(i)), start + 20_000),
                (raw_from_status(&StatusWord::nominal(addr)), start + 46_000),
            ]
        })
        .map(|(word, ns)| {
            let word = TimestampedWord::new(word, Timestamp::from_nanos(ns), BusId::A);
            serde_json::to_string(&word).unwrap()
        })
        .collect();
    std::fs::write(path, lines.join("\n")).unwrap();
}

/// `path` as a quoted TOML string.
fn toml_path(path: &Path) -> String {
    format!("{:?}", path.to_str().unwrap())
}

fn run_agent(dir: &Path, offload: &str) -> Output {
    let config = dir.join("agent.toml");
    let replay = toml_path(&dir.join("capture.jsonl"));
    std::fs::write(
        &config,
        format!(
            "[agent]\nname = \"nats-test\"\npassive_only = true\n\
             [adapter]\ntype = \"replay\"\nchannel = \"A\"\npath = {replay}\n\
             [offload]\nbatch_size = 100\nflush_interval_ms = 50\n{offload}"
        ),
    )
    .unwrap();
    std::process::Command::new(env!("CARGO_BIN_EXE_buslift-agent"))
        .arg(config)
        .output()
        .expect("run agent")
}

fn archived_data_words(path: &Path) -> Vec<u16> {
    let bytes = std::fs::read(path).unwrap();
    let file = Ch10File::new(&bytes);
    assert_eq!(file.scan().sequence_gaps, 0);
    file.messages_1553()
        .iter()
        .map(|m| m.message.words[1])
        .collect()
}

#[test]
fn streams_to_nats_and_archives_at_the_same_time() {
    let server = MockNats::start();
    let dir = tempfile::tempdir().unwrap();
    write_capture(&dir.path().join("capture.jsonl"), MESSAGES);
    let archive = dir.path().join("archive.ch10");

    let offload = format!(
        "sink = \"nats\"\nnats_url = \"{}\"\nsubject = \"mil1553.raw\"\n\
         encoding = \"protobuf\"\nsplit_by = \"rt\"\nch10_archive_path = {}\n",
        server.url,
        toml_path(&archive),
    );
    let out = run_agent(dir.path(), &offload);
    assert!(
        out.status.success(),
        "agent failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty(), "nothing goes to stdout");

    for i in 0..MESSAGES {
        let published = server.next();
        assert_eq!(published.subject, "mil1553.raw.3");
        assert_eq!(
            published.header("Content-Type"),
            Some("application/x-protobuf")
        );
        assert_eq!(published.header("X-Buslift-Source"), Some("nats-test"));
        let event = PayloadEncoding::Protobuf
            .decode(&published.payload)
            .unwrap();
        assert_eq!(event.decoded.data, [i]);
        assert!(event.validation.valid);
    }
    assert!(server.is_idle());
    assert_eq!(
        archived_data_words(&archive),
        (0..MESSAGES).collect::<Vec<_>>()
    );

    // A second run must not destroy the recording.
    let server = MockNats::start();
    let offload = format!(
        "sink = \"nats\"\nnats_url = \"{}\"\nch10_archive_path = {}\n",
        server.url,
        toml_path(&archive),
    );
    let out = run_agent(dir.path(), &offload);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("already exists"));
    assert_eq!(archived_data_words(&archive).len(), usize::from(MESSAGES));
}

#[test]
fn ch10_sink_writes_a_recording() {
    let dir = tempfile::tempdir().unwrap();
    write_capture(&dir.path().join("capture.jsonl"), MESSAGES);
    let recording = dir.path().join("out.ch10");

    let offload = format!(
        "sink = \"ch10\"
ch10_path = {}
",
        toml_path(&recording)
    );
    let out = run_agent(dir.path(), &offload);
    assert!(
        out.status.success(),
        "agent failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(archived_data_words(&recording).len(), usize::from(MESSAGES));
}

/// A broker that completes the handshake and then goes away for good.
fn vanishing_broker() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("nats://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        drop(listener);
        stream
            .write_all(b"INFO {\"max_payload\":1048576,\"headers\":true,\"proto\":1}\r\n")
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        while line != "PING\r\n" {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        stream.write_all(b"PONG\r\n").unwrap();
    });
    url
}

#[test]
fn losing_the_broker_does_not_lose_the_archive() {
    // More than the publisher and client queues can hold between them.
    const MESSAGES: u16 = 6000;
    let dir = tempfile::tempdir().unwrap();
    write_capture(&dir.path().join("capture.jsonl"), MESSAGES);
    let archive = dir.path().join("archive.ch10");

    let out = run_agent(
        dir.path(),
        &format!(
            "sink = \"nats\"\nnats_url = \"{}\"\nch10_archive_path = {}\n",
            vanishing_broker(),
            toml_path(&archive),
        ),
    );

    // Undelivered events are reported, but everything was recorded.
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("offload failed; continuing"));
    assert_eq!(
        archived_data_words(&archive),
        (0..MESSAGES).collect::<Vec<_>>()
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a live NATS server at NATS_URL (default nats://127.0.0.1:4222)"]
async fn streams_to_live_nats_and_archives_ch10() {
    const RTS: [u8; 3] = [3, 5, 7];
    let url = std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into());
    let prefix = format!("mil1553.live.{}", std::process::id());

    let client = async_nats::connect(&url).await.expect("a live NATS server");
    let mut subscriber = client.subscribe(format!("{prefix}.>")).await.unwrap();
    // Its own echo shows the server has registered the subscription.
    client
        .publish(format!("{prefix}.ready"), "ready".into())
        .await
        .unwrap();
    client.flush().await.unwrap();
    let ready = subscriber.next().await.unwrap();
    assert_eq!(ready.subject.as_str(), format!("{prefix}.ready"));

    let dir = tempfile::tempdir().unwrap();
    write_capture_for(&dir.path().join("capture.jsonl"), MESSAGES, &RTS);
    let archive = dir.path().join("archive.ch10");
    let offload = format!(
        "sink = \"nats\"\nnats_url = \"{url}\"\nsubject = \"{prefix}\"\n\
         encoding = \"protobuf\"\nsplit_by = \"rt\"\nch10_archive_path = {}\n",
        toml_path(&archive),
    );
    let agent_dir = dir.path().to_path_buf();
    let out = tokio::task::spawn_blocking(move || run_agent(&agent_dir, &offload))
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "agent failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    for i in 0..MESSAGES {
        let message = tokio::time::timeout(Duration::from_secs(5), subscriber.next())
            .await
            .unwrap_or_else(|_| panic!("message {i} of {MESSAGES} never arrived"))
            .unwrap();
        let rt = RTS[usize::from(i) % RTS.len()];
        assert_eq!(message.subject.as_str(), format!("{prefix}.{rt}"));
        let headers = message.headers.as_ref().expect("headers");
        for (name, value) in [
            ("Content-Type", "application/x-protobuf"),
            ("X-Buslift-Schema-Version", "1.0"),
            ("X-Buslift-Source", "nats-test"),
            ("X-Buslift-Bus", "A"),
        ] {
            let header = headers.get(name).map(async_nats::HeaderValue::as_str);
            assert_eq!(header, Some(value), "{name}");
        }
        let event = PayloadEncoding::Protobuf.decode(&message.payload).unwrap();
        assert_eq!(event.rt_address, rt);
        assert_eq!(event.decoded.data, [i]);
        assert!(event.validation.valid);
    }
    let extra = tokio::time::timeout(Duration::from_millis(200), subscriber.next()).await;
    assert!(extra.is_err(), "unexpected message: {extra:?}");
    assert_eq!(
        archived_data_words(&archive),
        (0..MESSAGES).collect::<Vec<_>>()
    );
    println!("{MESSAGES} events received from {url} and archived");
}
