//! Replay and offload (`capture`) commands.

use std::io::Write;

use anyhow::{Context, bail};
use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_core::BusId;
use milstd1553_io::{BusAdapter, BusCapture, FileReplayAdapter};
use milstd1553_offload::{JsonlSink, NormalizedEvent, Sink};
use milstd1553_sim::fixtures;
use serde_json::json;

#[cfg(feature = "arrow")]
use milstd1553_offload::ArrowIpcSink;
#[cfg(feature = "parquet")]
use milstd1553_offload::ParquetSink;

use crate::CaptureFormat;

use super::{EventTags, print_json};

fn replay_events(path: &str) -> anyhow::Result<(String, Vec<BmEvent>)> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
    let mut adapter =
        FileReplayAdapter::from_jsonl(path, &text).context("parsing JSONL replay file")?;
    let name = adapter.capabilities().name;
    adapter.open().context("opening replay adapter")?;
    let mut bm = BusMonitor::new();
    let mut events = Vec::new();
    loop {
        match adapter.next_word() {
            Ok(Some(w)) => events.extend(bm.push(w)),
            Ok(None) => {}
            Err(milstd1553_io::AdapterError::Exhausted) => break,
            Err(e) => return Err(anyhow::anyhow!(e)),
        }
    }
    events.extend(bm.flush());
    adapter.close().ok();
    Ok((name, events))
}

pub fn replay_file(path: &str, json_out: bool) -> anyhow::Result<()> {
    let (_name, events) = replay_events(path)?;
    summarize_events(&events, json_out);
    Ok(())
}

fn summarize_events(events: &[BmEvent], json_out: bool) {
    let mut messages = 0u32;
    let mut errors = 0u32;
    let mut timeouts = 0u32;
    let mut window_violations = 0u32;
    let mut gaps = 0u32;
    for ev in events {
        match ev {
            BmEvent::MessageObserved { .. } => messages += 1,
            BmEvent::ValidationError { .. } => errors += 1,
            BmEvent::ResponseTimeout { .. } => timeouts += 1,
            BmEvent::ResponseTimeViolation { .. } => window_violations += 1,
            BmEvent::GapViolation { .. } => gaps += 1,
            _ => {}
        }
    }
    if json_out {
        print_json(&json!({
            "events": events.len(),
            "messages": messages,
            "validation_errors": errors,
            "response_timeouts": timeouts,
            "response_window_violations": window_violations,
            "gap_violations": gaps,
        }));
    } else {
        println!("replay summary:");
        println!("  events observed:    {}", events.len());
        println!("  messages:           {messages}");
        println!("  validation errors:  {errors}");
        println!("  response timeouts:  {timeouts}");
        println!("  window violations:  {window_violations}");
        println!("  gap violations:     {gaps}");
    }
}

/// Send every observed message in `events` to `sink`, returning the count.
fn offload_messages(
    events: &[BmEvent],
    source: &str,
    tags: &EventTags<'_>,
    sink: &mut dyn Sink,
) -> anyhow::Result<u32> {
    let mut offloaded = 0u32;
    for ev in events {
        if let BmEvent::MessageObserved {
            message,
            validation,
        } = ev
        {
            let normalized = NormalizedEvent::from_message(source, message, validation)
                .with_tags(tags.aircraft, tags.flight);
            sink.send(&normalized)
                .map_err(|e| anyhow::anyhow!("offload failed: {e}"))?;
            offloaded += 1;
        }
    }
    sink.flush().map_err(|e| anyhow::anyhow!(e))?;
    Ok(offloaded)
}

/// Create `path` as a buffered output file.
fn create_out(path: &str) -> anyhow::Result<std::io::BufWriter<std::fs::File>> {
    let file = std::fs::File::create(path).with_context(|| format!("creating {path}"))?;
    Ok(std::io::BufWriter::new(file))
}

/// The required `--out` path for formats that cannot write to stdout.
fn require_out<'a>(out: Option<&'a str>, format: &str) -> anyhow::Result<&'a str> {
    out.ok_or_else(|| anyhow::anyhow!("--out <PATH> is required for --format {format}"))
}

pub fn capture(
    replay: &str,
    source: &str,
    format: CaptureFormat,
    out: Option<&str>,
    tags: EventTags<'_>,
) -> anyhow::Result<()> {
    let (_name, events) = replay_events(replay)?;
    let (offloaded, label) = match format {
        CaptureFormat::Jsonl => {
            let count = if let Some(path) = out {
                let file =
                    std::fs::File::create(path).with_context(|| format!("creating {path}"))?;
                let mut sink = JsonlSink::new(std::io::BufWriter::new(file));
                offload_messages(&events, source, &tags, &mut sink)?
            } else {
                let stdout = std::io::stdout();
                let mut sink = JsonlSink::new(stdout.lock());
                offload_messages(&events, source, &tags, &mut sink)?
            };
            (count, "JSONL")
        }
        CaptureFormat::Ch10 => {
            let path = require_out(out, "ch10")?;
            let mut sink = milstd1553_offload::Ch10Sink::new(create_out(path)?);
            let count = offload_messages(&events, source, &tags, &mut sink)?;
            sink.finish()?.flush()?;
            (count, "Chapter 10")
        }
        #[cfg(feature = "parquet")]
        CaptureFormat::Parquet => {
            let path = require_out(out, "parquet")?;
            let mut sink = ParquetSink::try_new(create_out(path)?)?;
            let count = offload_messages(&events, source, &tags, &mut sink)?;
            sink.finish()?.flush()?;
            (count, "Parquet")
        }
        #[cfg(feature = "arrow")]
        CaptureFormat::Arrow => {
            let path = require_out(out, "arrow")?;
            let mut sink = ArrowIpcSink::try_new_file(create_out(path)?)?;
            let count = offload_messages(&events, source, &tags, &mut sink)?;
            sink.finish()?.flush()?;
            (count, "Arrow IPC file")
        }
        #[cfg(feature = "arrow")]
        CaptureFormat::ArrowStream => {
            let count = if let Some(path) = out {
                let mut sink = ArrowIpcSink::try_new_stream(create_out(path)?)?;
                let count = offload_messages(&events, source, &tags, &mut sink)?;
                sink.finish()?.flush()?;
                count
            } else {
                let stdout = std::io::stdout();
                let mut sink =
                    ArrowIpcSink::try_new_stream(std::io::BufWriter::new(stdout.lock()))?;
                let count = offload_messages(&events, source, &tags, &mut sink)?;
                sink.finish()?.flush()?;
                count
            };
            (count, "Arrow IPC stream")
        }
    };
    eprintln!("offloaded {offloaded} message event(s) as {label}");
    Ok(())
}

/// Replay the 1553 messages of a `.ch10` recording through the bus monitor and
/// summarize the reconstructed events.
pub fn replay_ch10(path: &str, json_out: bool) -> anyhow::Result<()> {
    let mut adapter = milstd1553_io::Ch10ReplayAdapter::from_path(path, path)
        .with_context(|| format!("opening {path}"))?;
    adapter.open().map_err(|e| anyhow::anyhow!(e))?;
    let mut bm = BusMonitor::new();
    let mut events = Vec::new();
    loop {
        match adapter.next_word() {
            Ok(Some(word)) => events.extend(bm.push(word)),
            Ok(None) | Err(milstd1553_io::AdapterError::Exhausted) => break,
            Err(e) => bail!("replay error: {e}"),
        }
    }
    events.extend(bm.flush());
    summarize_events(&events, json_out);
    Ok(())
}

pub fn offload_test(json_out: bool) -> anyhow::Result<()> {
    // Build one BC-to-RT fixture, reconstruct it, and offload the event.
    let words = fixtures::bc_to_rt(3, 12, &[0x1111, 0x2222], BusId::A);
    let mut bm = BusMonitor::new();
    let mut event = None;
    for w in words {
        for ev in bm.push(w) {
            if let BmEvent::MessageObserved {
                message,
                validation,
            } = ev
            {
                event = Some(NormalizedEvent::from_message(
                    "offload-test",
                    &message,
                    &validation,
                ));
            }
        }
    }
    let event = event.context("fixture did not reconstruct a message")?;
    if json_out {
        print_json(&json!(event));
    } else {
        println!("offload-test produced 1 event:");
        println!("  {}", event.to_json_line().unwrap_or_default());
    }
    Ok(())
}

#[cfg(test)]
mod replay_tests {
    use milstd1553_core::{Timestamp, TimestampedWord};

    use super::*;

    #[test]
    fn replay_surfaces_trailing_incomplete_message() {
        let command = milstd1553_core::CommandWord::new(
            milstd1553_core::RemoteTerminalAddress::new(3).unwrap(),
            milstd1553_core::TransmitReceive::Receive,
            milstd1553_core::Subaddress::new(1).unwrap(),
            2,
        )
        .unwrap();
        let word = TimestampedWord::new(
            milstd1553_codec::raw_from_command(&command),
            Timestamp::from_nanos(0),
            BusId::A,
        );
        let path =
            std::env::temp_dir().join(format!("buslift-truncated-{}.jsonl", std::process::id()));
        std::fs::write(&path, serde_json::to_string(&word).unwrap()).unwrap();

        let result = replay_events(path.to_str().unwrap());
        std::fs::remove_file(&path).ok();

        let (_, events) = result.unwrap();
        assert!(events.iter().any(|e| matches!(
            e,
            BmEvent::MessageObserved { validation, .. } if !validation.is_valid()
        )));
    }

    fn write_complete_replay(name: &str) -> std::path::PathBuf {
        let addr = milstd1553_core::RemoteTerminalAddress::new(3).unwrap();
        let command = milstd1553_core::CommandWord::new(
            addr,
            milstd1553_core::TransmitReceive::Receive,
            milstd1553_core::Subaddress::new(1).unwrap(),
            1,
        )
        .unwrap();
        let words = [
            (milstd1553_codec::raw_from_command(&command), 5_000),
            (
                milstd1553_codec::raw_from_data(milstd1553_core::DataWord::new(0xABCD)),
                25_000,
            ),
            (
                milstd1553_codec::raw_from_status(&milstd1553_core::StatusWord::nominal(addr)),
                51_000,
            ),
        ];
        let text = words
            .iter()
            .map(|(word, ns)| {
                let word = TimestampedWord::new(*word, Timestamp::from_nanos(*ns), BusId::A);
                serde_json::to_string(&word).unwrap()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let path = std::env::temp_dir().join(format!("buslift-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        path
    }

    #[cfg(feature = "arrow")]
    fn assert_capture_batch(batch: &arrow_array::RecordBatch, tags: EventTags<'_>) {
        use arrow_array::Array;
        use arrow_array::cast::AsArray;
        use arrow_array::types::{UInt8Type, UInt16Type, UInt64Type};

        assert_eq!(
            batch.schema().fields(),
            milstd1553_offload::normalized_event_schema().fields()
        );
        assert_eq!(batch.num_rows(), 1);
        let col = |name: &str| batch.column_by_name(name).unwrap();
        assert_eq!(col("source").as_string::<i32>().value(0), "cli-test");
        for (name, tag) in [("aircraft_id", tags.aircraft), ("flight_id", tags.flight)] {
            let column = col(name).as_string::<i32>();
            match tag {
                Some(tag) => assert_eq!(column.value(0), tag),
                None => assert!(column.is_null(0), "{name} should be null"),
            }
        }
        assert_eq!(col("bus").as_string::<i32>().value(0), "A");
        assert_eq!(
            col("timestamp_ns").as_primitive::<UInt64Type>().value(0),
            5_000
        );
        assert_eq!(col("message_type").as_string::<i32>().value(0), "bc_to_rt");
        assert_eq!(col("rt_address").as_primitive::<UInt8Type>().value(0), 3);
        assert!(col("valid").as_boolean().value(0));
        let raw = col("raw_words").as_list::<i32>().value(0);
        assert_eq!(raw.len(), 3);
        let data = col("data").as_list::<i32>().value(0);
        assert_eq!(data.as_primitive::<UInt16Type>().values(), &[0xABCD]);
    }

    #[cfg(feature = "parquet")]
    #[test]
    fn capture_writes_readable_parquet() {
        use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;

        let replay = write_complete_replay("cap-parquet.jsonl");
        let out = replay.with_extension("parquet");
        let tags = EventTags {
            aircraft: Some("tail-687"),
            flight: Some("sortie-01"),
        };
        let result = capture(
            replay.to_str().unwrap(),
            "cli-test",
            CaptureFormat::Parquet,
            out.to_str(),
            tags,
        );
        std::fs::remove_file(&replay).ok();
        result.unwrap();
        let batches: Vec<_> =
            ParquetRecordBatchReaderBuilder::try_new(std::fs::File::open(&out).unwrap())
                .unwrap()
                .build()
                .unwrap()
                .map(Result::unwrap)
                .collect();
        std::fs::remove_file(&out).ok();
        assert_eq!(batches.len(), 1);
        assert_capture_batch(&batches[0], tags);
    }

    #[cfg(feature = "arrow")]
    #[test]
    fn capture_writes_readable_arrow_ipc() {
        let replay = write_complete_replay("cap-arrow.jsonl");
        let out = replay.with_extension("arrow");
        let tags = EventTags::default();
        let result = capture(
            replay.to_str().unwrap(),
            "cli-test",
            CaptureFormat::Arrow,
            out.to_str(),
            tags,
        );
        std::fs::remove_file(&replay).ok();
        result.unwrap();
        let batches: Vec<_> =
            arrow_ipc::reader::FileReader::try_new(std::fs::File::open(&out).unwrap(), None)
                .unwrap()
                .map(Result::unwrap)
                .collect();
        std::fs::remove_file(&out).ok();
        assert_eq!(batches.len(), 1);
        assert_capture_batch(&batches[0], tags);
    }

    #[cfg(feature = "arrow")]
    #[test]
    fn capture_arrow_requires_out() {
        let replay = write_complete_replay("cap-noout.jsonl");
        let err = capture(
            replay.to_str().unwrap(),
            "cli-test",
            CaptureFormat::Arrow,
            None,
            EventTags::default(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("--out"), "{err}");
        std::fs::remove_file(&replay).ok();
    }

    #[test]
    fn capture_writes_readable_ch10() {
        let replay = write_complete_replay("cap-ch10.jsonl");
        let out = replay.with_extension("ch10");
        let result = capture(
            replay.to_str().unwrap(),
            "cli-test",
            CaptureFormat::Ch10,
            out.to_str(),
            EventTags::default(),
        );
        std::fs::remove_file(&replay).ok();
        result.unwrap();
        let bytes = std::fs::read(&out).unwrap();
        std::fs::remove_file(&out).ok();
        let file = irig106::Ch10File::new(&bytes);
        let report = file.scan();
        assert!(report.tmats_first);
        assert_eq!(report.ms1553_message_count, 1);
        let messages = file.messages_1553();
        assert!(messages[0].message.words.contains(&0xABCD));
    }

    #[test]
    fn capture_ch10_requires_out() {
        let replay = write_complete_replay("cap-ch10-noout.jsonl");
        let err = capture(
            replay.to_str().unwrap(),
            "cli-test",
            CaptureFormat::Ch10,
            None,
            EventTags::default(),
        )
        .unwrap_err();
        std::fs::remove_file(&replay).ok();
        assert!(err.to_string().contains("--out"), "{err}");
    }
}
