//! Command handlers. All operations are passive (decode/validate/replay).

use anyhow::{Context, bail};
use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_codec::{decode_command, decode_data, decode_status, odd_parity_bit};
use milstd1553_core::{BusId, RawWord, SyncType, Timestamp, TimestampedWord, TransmitReceive};
use milstd1553_io::{AdapterCapabilities, BusAdapter, BusCapture, FileReplayAdapter};
use milstd1553_offload::{JsonlSink, NormalizedEvent, Sink};
use milstd1553_sim::fixtures;
use milstd1553_validate::{Rule, ValidationReport, validate_command_word, validate_status_word};
use serde_json::json;

#[cfg(feature = "arinc429")]
use arinc_429::{Arinc429Word, Label};

#[cfg(feature = "arinc429")]
use crate::util::parse_arinc429_word;
use crate::util::{parse_word, parse_words};
use crate::{Bus, FixtureKind, WordKind};

fn bus_id(bus: Bus) -> BusId {
    match bus {
        Bus::A => BusId::A,
        Bus::B => BusId::B,
    }
}

fn print_json(value: &serde_json::Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).unwrap_or_default()
    );
}

fn report_to_json(report: &ValidationReport) -> serde_json::Value {
    let view = milstd1553_offload::ValidationView::from_report(report);
    json!(view)
}

fn print_report_human(report: &ValidationReport) {
    if report.is_valid() && report.warnings.is_empty() {
        println!("  valid: yes (no findings)");
        return;
    }
    println!("  valid: {}", report.is_valid());
    for f in &report.errors {
        println!(
            "  ERROR   {:?}  [{}] {}",
            f.rule,
            f.rule.paragraph(),
            f.rule.summary()
        );
    }
    for f in &report.warnings {
        println!(
            "  WARNING {:?}  [{}] {}",
            f.rule,
            f.rule.paragraph(),
            f.rule.summary()
        );
    }
}

pub fn decode_word(word: &str, kind: WordKind, json_out: bool) -> anyhow::Result<()> {
    let value = parse_word(word)?;
    match kind {
        WordKind::Command => {
            let cmd = decode_command(value).context("not a valid command word")?;
            if json_out {
                print_json(&json!({
                    "kind": "command",
                    "raw": format!("0x{value:04X}"),
                    "fields": cmd,
                    "is_mode_command": cmd.is_mode_command(),
                    "is_broadcast": cmd.is_broadcast(),
                    "word_count": cmd.word_count().map(milstd1553_core::WordCount::get),
                    "mode_code": cmd.mode_code().map(milstd1553_core::ModeCode::value),
                    "parity_bit": odd_parity_bit(value),
                }));
            } else {
                println!("command word 0x{value:04X}");
                println!("  rt_address: {}", cmd.rt_address.value());
                println!("  direction:  {:?}", cmd.tr);
                println!("  subaddress: {}", cmd.subaddress.value());
                match cmd.word_count() {
                    Some(wc) => println!("  word_count: {}", wc.get()),
                    None => println!(
                        "  mode_code:  {}",
                        cmd.mode_code().map_or(-1, |m| i32::from(m.value()))
                    ),
                }
                println!("  broadcast:  {}", cmd.is_broadcast());
                println!("  parity_bit: {}", u8::from(odd_parity_bit(value)));
            }
        }
        WordKind::Status => {
            let status = decode_status(value).context("not a valid status word")?;
            if json_out {
                print_json(&json!({
                    "kind": "status",
                    "raw": format!("0x{value:04X}"),
                    "fields": status,
                    "parity_bit": odd_parity_bit(value),
                }));
            } else {
                println!("status word 0x{value:04X}");
                println!("  rt_address:     {}", status.rt_address.value());
                println!("  message_error:  {}", status.message_error);
                println!("  service_request:{}", status.service_request);
                println!("  busy:           {}", status.busy);
                println!("  terminal_flag:  {}", status.terminal_flag);
                println!("  parity_bit:     {}", u8::from(odd_parity_bit(value)));
            }
        }
        WordKind::Data => {
            let data = decode_data(value);
            if json_out {
                print_json(&json!({
                    "kind": "data",
                    "raw": format!("0x{value:04X}"),
                    "value": data.value(),
                    "parity_bit": odd_parity_bit(value),
                }));
            } else {
                println!("data word 0x{value:04X}");
                println!("  value:      {} (0x{value:04X})", data.value());
                println!("  parity_bit: {}", u8::from(odd_parity_bit(value)));
            }
        }
    }
    Ok(())
}

/// Decode a single raw 32-bit ARINC 429 word (§2.1.4): label (octal), SDI, SSM,
/// sign bit, 19-bit data field, and the transmitted parity bit plus whether the
/// word has valid odd parity (§2.4.6).
#[cfg(feature = "arinc429")]
pub fn decode_arinc429_word(word: &str, json_out: bool) -> anyhow::Result<()> {
    let value = parse_arinc429_word(word)?;
    let w = Arinc429Word::from_u32(value);
    let label = Label::from(w.label());
    if json_out {
        print_json(&json!({
            "kind": "arinc429",
            "raw": format!("0x{value:08X}"),
            "label_octal": label.to_string(),
            "label": w.label(),
            "sdi": w.sdi(),
            "ssm_bits": w.ssm_bits(),
            "sign_bit": w.sign_bit(),
            "data_field": w.data_field(),
            "parity_bit": w.parity_bit(),
            "parity_valid": w.check_parity(),
        }));
    } else {
        println!("arinc429 word 0x{value:08X}");
        println!("  label (octal): {label}");
        println!("  sdi:           {}", w.sdi());
        println!("  ssm_bits:      {:#04b}", w.ssm_bits());
        println!("  sign_bit:      {}", w.sign_bit());
        println!(
            "  data_field:    {} (0x{:05X})",
            w.data_field(),
            w.data_field()
        );
        println!("  parity_bit:    {}", u8::from(w.parity_bit()));
        println!("  parity_valid:  {}", w.check_parity());
    }
    Ok(())
}

pub fn validate_word(word: &str, kind: WordKind, json_out: bool) -> anyhow::Result<()> {
    let value = parse_word(word)?;
    let report = match kind {
        WordKind::Command => {
            let cmd = decode_command(value).context("not a valid command word")?;
            validate_command_word(&cmd)
        }
        WordKind::Status => {
            let status = decode_status(value).context("not a valid status word")?;
            validate_status_word(&status)
        }
        WordKind::Data => bail!("data words have no field-level validation rules; use decode-word"),
    };
    if json_out {
        print_json(
            &json!({ "raw": format!("0x{value:04X}"), "validation": report_to_json(&report) }),
        );
    } else {
        println!("validate {word} (0x{value:04X})");
        print_report_human(&report);
    }
    Ok(())
}

/// Assign sync categories to a bare word list using the leading command word's
/// transfer format (§4.3.3.6). Covers BC-to-RT, RT-to-BC, and mode commands;
/// for richer captures use `replay-file` with explicit syncs.
fn build_stream(words: &[u16]) -> anyhow::Result<Vec<TimestampedWord>> {
    let cmd = decode_command(words[0]).context("first word is not a valid command word")?;
    let rest = words.len() - 1;
    let mut syncs = vec![SyncType::CommandStatus];
    if cmd.is_mode_command() {
        // Receive mode-with-data is the only mode form where a data word
        // precedes the status word on the wire: command, data, status
        // (§4.3.3.6.6). All other mode forms are command, status[, data]
        // (§4.3.3.6.4/.5).
        let receive_with_data = cmd.tr == TransmitReceive::Receive
            && cmd
                .mode_code()
                .is_some_and(milstd1553_core::ModeCode::requires_data_word);
        for i in 0..rest {
            let sync = if receive_with_data {
                // The trailing word is the status; everything before is data.
                if i + 1 == rest {
                    SyncType::CommandStatus
                } else {
                    SyncType::Data
                }
            } else if i == 0 {
                SyncType::CommandStatus
            } else {
                SyncType::Data
            };
            syncs.push(sync);
        }
    } else if cmd.tr == TransmitReceive::Receive {
        let count = cmd.word_count().map_or(0, |w| w.get() as usize);
        for _ in 0..count.min(rest) {
            syncs.push(SyncType::Data);
        }
        while syncs.len() < words.len() {
            syncs.push(SyncType::CommandStatus);
        }
    } else {
        if rest >= 1 {
            syncs.push(SyncType::CommandStatus);
        }
        while syncs.len() < words.len() {
            syncs.push(SyncType::Data);
        }
    }

    let mut stream = Vec::with_capacity(words.len());
    let mut t = 0u64;
    for (value, sync) in words.iter().zip(syncs) {
        let raw = RawWord::new(sync, *value, odd_parity_bit(*value));
        stream.push(TimestampedWord::new(
            raw,
            Timestamp::from_nanos(t),
            BusId::A,
        ));
        t += 26_000; // one word-time (20 us) + nominal 6 us spacing
    }
    Ok(stream)
}

fn reconstruct(words: &[u16]) -> anyhow::Result<Vec<BmEvent>> {
    let stream = build_stream(words)?;
    let mut bm = BusMonitor::new();
    let mut events = Vec::new();
    for w in stream {
        events.extend(bm.push(w));
    }
    Ok(events)
}

pub fn decode_message(words: &str, json_out: bool) -> anyhow::Result<()> {
    let words = parse_words(words)?;
    let events = reconstruct(&words)?;
    for ev in &events {
        if let BmEvent::MessageObserved {
            message,
            validation,
        } = ev
        {
            let normalized = NormalizedEvent::from_message("buslift-cli", message, validation);
            if json_out {
                print_json(&json!(normalized));
            } else {
                println!("message: {}", normalized.message_type);
                println!("  rt_address: {}", normalized.rt_address);
                println!("  subaddress: {:?}", normalized.subaddress);
                println!("  direction:  {}", normalized.direction);
                println!("  word_count: {:?}", normalized.word_count);
                println!("  raw_words:  {}", normalized.raw_words.join(" "));
                print_report_human(validation);
            }
            return Ok(());
        }
    }
    bail!("no complete message could be reconstructed from the provided words")
}

pub fn validate_message(words: &str, json_out: bool) -> anyhow::Result<()> {
    let words = parse_words(words)?;
    let cmd = decode_command(words[0]).context("first word is not a valid command word")?;
    // Reconstruct to obtain the assembled message, then validate it.
    let events = reconstruct(&words)?;
    let report = events
        .iter()
        .find_map(|e| match e {
            BmEvent::MessageObserved { validation, .. } => Some(validation.clone()),
            _ => None,
        })
        .unwrap_or_else(|| validate_command_word(&cmd));
    if json_out {
        print_json(&report_to_json(&report));
    } else {
        println!("validate message ({} words)", words.len());
        print_report_human(&report);
    }
    Ok(())
}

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

pub fn capture(replay: &str, source: &str) -> anyhow::Result<()> {
    let (_name, events) = replay_events(replay)?;
    let stdout = std::io::stdout();
    let mut sink = JsonlSink::new(stdout.lock());
    let mut offloaded = 0u32;
    for ev in &events {
        if let BmEvent::MessageObserved {
            message,
            validation,
        } = ev
        {
            let normalized = NormalizedEvent::from_message(source, message, validation);
            sink.send(&normalized)
                .map_err(|e| anyhow::anyhow!("offload failed: {e}"))?;
            offloaded += 1;
        }
    }
    sink.flush().map_err(|e| anyhow::anyhow!(e))?;
    eprintln!("offloaded {offloaded} message event(s) as JSONL");
    Ok(())
}

/// Summarize a `.ch10` recording (§10.6.2): packet/channel counts, TMATS and
/// time-packet presence, sequence continuity, and the RTC time span.
pub fn ch10_info(path: &str, json_out: bool) -> anyhow::Result<()> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {path}"))?;
    let report = irig106::Ch10File::new(&bytes).scan();
    let span_ticks = report.rtc_span();
    // Each RTC tick is 100 ns (10 MHz, §11.2.1.1i).
    let span_ns = span_ticks.map(|t| t.saturating_mul(irig106::RTC_TICK_NANOS));

    if json_out {
        #[allow(unused_mut)]
        let mut obj = json!({
            "packets": report.packet_count,
            "channels": report.channels.iter().map(|(id, n)| json!({"channel_id": id, "packets": n})).collect::<Vec<_>>(),
            "tmats_packets": report.tmats_count,
            "tmats_first": report.tmats_first,
            "time_packets": report.time_packet_count,
            "ms1553_packets": report.ms1553_packet_count,
            "ms1553_messages": report.ms1553_message_count,
            "sequence_gaps": report.sequence_gaps,
            "data_overflows": report.data_overflows,
            "rtc_min": report.min_rtc,
            "rtc_max": report.max_rtc,
            "rtc_span_ticks": span_ticks,
            "rtc_span_ns": span_ns,
        });
        #[cfg(feature = "arinc429")]
        if let Some(map) = obj.as_object_mut() {
            let stats = arinc429_stats(&bytes);
            map.insert("arinc429_packets".into(), json!(stats.packets));
            map.insert("arinc429_words".into(), json!(stats.words));
            map.insert(
                "arinc429_labels".into(),
                json!(
                    stats
                        .channels
                        .iter()
                        .map(|(id, labels)| json!({
                            "channel_id": id,
                            "unique_labels": labels.len(),
                            "labels_octal": labels
                                .iter()
                                .map(|l| Label::from(*l).to_string())
                                .collect::<Vec<_>>(),
                        }))
                        .collect::<Vec<_>>()
                ),
            );
        }
        print_json(&obj);
    } else {
        println!("ch10 recording: {path}");
        println!("  packets:            {}", report.packet_count);
        println!(
            "  tmats packets:      {} (first: {})",
            report.tmats_count, report.tmats_first
        );
        println!("  time packets:       {}", report.time_packet_count);
        println!("  1553 packets:       {}", report.ms1553_packet_count);
        println!("  1553 messages:      {}", report.ms1553_message_count);
        println!("  sequence gaps:      {}", report.sequence_gaps);
        println!("  data overflows:     {}", report.data_overflows);
        match span_ns {
            Some(ns) => println!(
                "  rtc span:           {} ticks ({ns} ns)",
                span_ticks.unwrap_or(0)
            ),
            None => println!("  rtc span:           n/a"),
        }
        println!("  channels:");
        for (id, n) in &report.channels {
            println!("    0x{id:04X}: {n} packet(s)");
        }
        #[cfg(feature = "arinc429")]
        {
            let stats = arinc429_stats(&bytes);
            println!("  arinc429 packets:   {}", stats.packets);
            println!("  arinc429 words:     {}", stats.words);
            println!("  arinc429 labels:");
            for (id, labels) in &stats.channels {
                let shown: Vec<String> = labels
                    .iter()
                    .take(8)
                    .map(|l| Label::from(*l).to_string())
                    .collect();
                let suffix = if shown.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", shown.join(" "))
                };
                println!("    0x{id:04X}: {} unique label(s){suffix}", labels.len());
            }
        }
    }
    Ok(())
}

/// Per-channel ARINC 429 (`0x38`) statistics gathered from a `.ch10` recording
/// (§11.2.8): packet/word totals and the set of unique labels seen per channel.
#[cfg(feature = "arinc429")]
struct Arinc429Stats {
    packets: u64,
    words: u64,
    /// `(channel_id, unique labels)` in first-seen channel order; labels sorted.
    channels: Vec<(u16, std::collections::BTreeSet<u8>)>,
}

/// Scan a recording's `0x38` packets, counting packets/words and collecting the
/// unique ARINC 429 labels (§2.6.1.4) seen on each channel.
#[cfg(feature = "arinc429")]
fn arinc429_stats(bytes: &[u8]) -> Arinc429Stats {
    use irig106::{PacketBody, parse_body};

    let mut stats = Arinc429Stats {
        packets: 0,
        words: 0,
        channels: Vec::new(),
    };
    for packet in irig106::Ch10File::new(bytes).packets() {
        let channel_id = packet.header().channel_id;
        if let Ok(PacketBody::Arinc429(body)) = parse_body(packet.header(), packet.body()) {
            stats.packets += 1;
            stats.words = stats
                .words
                .saturating_add(u64::try_from(body.messages.len()).unwrap_or(u64::MAX));
            let idx = if let Some(i) = stats.channels.iter().position(|(id, _)| *id == channel_id) {
                i
            } else {
                stats
                    .channels
                    .push((channel_id, std::collections::BTreeSet::new()));
                stats.channels.len() - 1
            };
            for message in &body.messages {
                stats.channels[idx].1.insert(message.word.label());
            }
        }
    }
    stats
}

/// Per-label running statistics accumulated while decoding a recording.
#[cfg(feature = "arinc429")]
struct LabelStat {
    name: String,
    unit: String,
    /// Words whose SSM marked the value valid (§2.4.5).
    valid: u64,
    min: f64,
    max: f64,
    last: f64,
}

/// CSV-escape a field: wrap in double quotes and double inner quotes only when
/// the field contains a comma, quote, or newline.
#[cfg(feature = "arinc429")]
fn csv_escape(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains([',', '"', '\n', '\r']) {
        std::borrow::Cow::Owned(format!("\"{}\"", s.replace('"', "\"\"")))
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

/// One decoded, valid engineering sample: timestamp (seconds since the first
/// packet), conventional label, and scaled value.
#[cfg(feature = "arinc429")]
struct Arinc429Sample {
    t_s: f64,
    label: u8,
    value: f64,
}

/// Decode every ARINC 429 (`0x38`) word in `bytes`, returning the total word
/// count and the valid engineering samples (§2.4.5) for labels present in
/// `icd`, in file order. Word timing uses each packet's relative time counter
/// (RTC, 10 MHz, §11.2.1.1i) relative to the recording's first packet.
#[cfg(feature = "arinc429")]
fn collect_arinc429_samples(bytes: &[u8], icd: &crate::icd::Icd) -> (u64, Vec<Arinc429Sample>) {
    use irig106::{PacketBody, parse_body};

    let min_rtc = irig106::Ch10File::new(bytes).scan().min_rtc.unwrap_or(0);
    let mut total_words: u64 = 0;
    let mut samples = Vec::new();
    for packet in irig106::Ch10File::new(bytes).packets() {
        let t_nanos = packet
            .header()
            .rtc
            .saturating_sub(min_rtc)
            .saturating_mul(irig106::RTC_TICK_NANOS);
        // Recording spans minutes; nanosecond magnitudes stay well within f64's
        // exact-integer range, so the seconds conversion is not lossy here.
        #[allow(clippy::cast_precision_loss)]
        let t_s = (t_nanos as f64) / 1e9;
        let Ok(PacketBody::Arinc429(body)) = parse_body(packet.header(), packet.body()) else {
            continue;
        };
        for message in &body.messages {
            total_words += 1;
            let label = message.word.label();
            let Some(entry) = icd.by_label.get(&label) else {
                continue;
            };
            if let Ok(ev) = arinc_429::bnr::decode(message.word, &entry.def)
                && ev.is_valid()
            {
                samples.push(Arinc429Sample {
                    t_s,
                    label,
                    value: ev.value,
                });
            }
        }
    }
    (total_words, samples)
}

/// Decode the ARINC 429 (`0x38`) words of a `.ch10` recording into engineering
/// values using one or more ICD CSV files (§2.4.5). Prints a per-label summary
/// (count/min/max/last) by default, a `t_s,label,param,value,unit` time series
/// with `--csv`, or a JSON summary with `--json`.
#[cfg(feature = "arinc429")]
pub fn decode_arinc429(
    path: &str,
    icd_paths: &[String],
    csv_out: bool,
    json_out: bool,
) -> anyhow::Result<()> {
    use std::collections::BTreeMap;

    let bytes = std::fs::read(path).with_context(|| format!("reading {path}"))?;
    let icd = crate::icd::load_many(icd_paths)?;
    if icd.by_label.is_empty() {
        bail!("no usable (BNR/UBNR) parameters found in ICD file(s)");
    }

    let (total_words, samples) = collect_arinc429_samples(&bytes, &icd);

    if csv_out {
        println!("t_s,label,param,value,unit");
        for s in &samples {
            // Labels in `samples` are present in `icd` by construction.
            let entry = &icd.by_label[&s.label];
            println!(
                "{:.3},{:03o},{},{},{}",
                s.t_s,
                s.label,
                csv_escape(&entry.name),
                s.value,
                csv_escape(&entry.unit),
            );
        }
        return Ok(());
    }

    let mut stats: BTreeMap<u8, LabelStat> = BTreeMap::new();
    for s in &samples {
        let entry = &icd.by_label[&s.label];
        let stat = stats.entry(s.label).or_insert_with(|| LabelStat {
            name: entry.name.clone(),
            unit: entry.unit.clone(),
            valid: 0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
            last: 0.0,
        });
        stat.valid += 1;
        stat.last = s.value;
        stat.min = stat.min.min(s.value);
        stat.max = stat.max.max(s.value);
    }

    if json_out {
        let params: Vec<_> = stats
            .iter()
            .map(|(label, s)| {
                json!({
                    "label_octal": format!("{label:03o}"),
                    "label": label,
                    "name": s.name,
                    "unit": s.unit,
                    "samples": s.valid,
                    "min": finite_or_null(s.min),
                    "max": finite_or_null(s.max),
                    "last": if s.valid > 0 { json!(s.last) } else { serde_json::Value::Null },
                })
            })
            .collect();
        print_json(&json!({
            "path": path,
            "arinc429_words_total": total_words,
            "parameters_mapped": icd.by_label.len(),
            "parameters": params,
        }));
    } else {
        println!("arinc429 engineering decode: {path}");
        println!(
            "  total 429 words: {total_words}   mapped labels: {}   icd rows skipped (non-BNR): {}",
            icd.by_label.len(),
            icd.skipped_unsupported
        );
        println!(
            "  {:<28} {:>5} {:>9} {:>14} {:>14} {:>14}  unit",
            "param", "label", "samples", "min", "max", "last"
        );
        for (label, s) in &stats {
            println!(
                "  {:<28} {:>5} {:>9} {:>14.3} {:>14.3} {:>14.3}  {}",
                truncate(&s.name, 28),
                format!("{label:03o}"),
                s.valid,
                if s.min.is_finite() { s.min } else { 0.0 },
                if s.max.is_finite() { s.max } else { 0.0 },
                s.last,
                s.unit,
            );
        }
    }
    Ok(())
}

/// JSON number for a finite `f64`, else `null`.
#[cfg(feature = "arinc429")]
fn finite_or_null(v: f64) -> serde_json::Value {
    if v.is_finite() {
        json!(v)
    } else {
        serde_json::Value::Null
    }
}

/// Truncate a string to at most `max` chars for table layout.
#[cfg(feature = "arinc429")]
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
    }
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

#[allow(clippy::unnecessary_wraps)]
pub fn print_capabilities(json_out: bool) -> anyhow::Result<()> {
    // The CLI exposes only passive adapters; report the replay adapter's caps.
    let caps = AdapterCapabilities::passive("file-replay");
    if json_out {
        print_json(&json!({
            "name": caps.name,
            "passive_only": caps.passive_only,
            "hardware_timestamps": caps.hardware_timestamps,
            "buses": caps.buses.iter().map(|b| format!("{b:?}")).collect::<Vec<_>>(),
        }));
    } else {
        println!("adapter: {}", caps.name);
        println!("  passive_only:        {}", caps.passive_only);
        println!("  hardware_timestamps: {}", caps.hardware_timestamps);
        println!("  buses:               {:?}", caps.buses);
    }
    Ok(())
}

pub fn generate_fixtures(
    kind: FixtureKind,
    rt: u8,
    sa: u8,
    mode_code: u8,
    data: &str,
    bus: Bus,
) -> anyhow::Result<()> {
    let data_words = if data.trim().is_empty() {
        Vec::new()
    } else {
        parse_words(data)?
    };
    // Validate the 5-bit fields up front so we never hand an out-of-range value
    // to the fixture builders (§4.3.3.5.1.2/.4): RT address, subaddress, and
    // mode code are each 0..=31.
    if rt > 31 {
        bail!("rt address {rt} out of range (0..=31)");
    }
    if matches!(kind, FixtureKind::BcToRt | FixtureKind::RtToBc) && sa > 31 {
        bail!("subaddress {sa} out of range (0..=31)");
    }
    if matches!(kind, FixtureKind::Mode) && mode_code > 31 {
        bail!("mode code {mode_code} out of range (0..=31)");
    }
    let bus = bus_id(bus);
    let words = match kind {
        FixtureKind::BcToRt => fixtures::bc_to_rt(rt, sa, &data_words, bus),
        FixtureKind::RtToBc => fixtures::rt_to_bc(rt, sa, &data_words, bus),
        FixtureKind::Mode => fixtures::mode_without_data(rt, mode_code, bus),
    };
    for w in &words {
        println!(
            "{}",
            serde_json::to_string(w).context("serializing fixture word")?
        );
    }
    Ok(())
}

#[allow(clippy::unnecessary_wraps)]
pub fn compliance_report(json_out: bool) -> anyhow::Result<()> {
    if json_out {
        let rules: Vec<_> = Rule::ALL
            .iter()
            .map(|r| {
                json!({
                    "rule": format!("{r:?}"),
                    "paragraph": r.paragraph(),
                    "summary": r.summary(),
                })
            })
            .collect();
        print_json(&json!({ "standard": "MIL-STD-1553C", "rules": rules }));
    } else {
        println!(
            "MIL-STD-1553C compliance matrix ({} rules)",
            Rule::ALL.len()
        );
        for r in Rule::ALL {
            println!(
                "  {:<28} [{}]  {}",
                format!("{r:?}"),
                r.paragraph(),
                r.summary()
            );
        }
    }
    Ok(())
}

#[cfg(all(test, feature = "arinc429"))]
mod arinc429_tests {
    use super::*;
    use irig106::body::data_type;
    use irig106::{AbsoluteTime, Ch10Writer, ChecksumType, PacketWriter};

    /// Build an ARINC 429 word: bit-reversed `label` (bits 1-8), `magnitude`
    /// starting at on-wire bit 12 (index 11), `ssm` in bits 30-31, positive
    /// sign, with correct odd parity in bit 32 (§2.4.5/§2.4.6).
    fn make_word(label: u8, magnitude: u32, ssm: u8) -> u32 {
        let on_wire_label = u32::from(label.reverse_bits());
        let data = (magnitude & 0x1_FFFF) << 11;
        let ssm_bits = (u32::from(ssm) & 0x3) << 29;
        let w = on_wire_label | data | ssm_bits;
        if w.count_ones().is_multiple_of(2) {
            w | (1 << 31)
        } else {
            w
        }
    }

    /// ARINC 429 intra-packet header (§11.2.8.2): gap time only, high-speed, bus 0.
    fn iph(gap_time: u32) -> u32 {
        (gap_time & 0x000F_FFFF) | (1 << 21)
    }

    fn arinc429_body(words: &[u32]) -> Vec<u8> {
        let count = u32::try_from(words.len()).unwrap();
        let mut body = (count & 0xFFFF).to_le_bytes().to_vec();
        for (i, word) in words.iter().enumerate() {
            let gap = 0x10 * (u32::try_from(i).unwrap() + 1);
            body.extend_from_slice(&iph(gap).to_le_bytes());
            body.extend_from_slice(&word.to_le_bytes());
        }
        body
    }

    /// A `.ch10` with TMATS + time + one ARINC 429 packet carrying `words`.
    fn synthetic_ch10(words: &[u32]) -> Vec<u8> {
        let mut writer = Ch10Writer::new();
        writer.push_tmats(0x0000, 0, "G\\106:11;\r\n");
        writer.push_time_packet(0x0000, 1_000, AbsoluteTime::from_nanos(1_000_000_000_000));
        let mut bytes = writer.into_bytes();
        PacketWriter::new(
            0x0310,
            data_type::ARINC_429_FORMAT_0,
            10_000,
            arinc429_body(words),
        )
        .with_checksum(ChecksumType::Sixteen)
        .write_to(&mut bytes);
        bytes
    }

    fn icd_from(csv: &str) -> crate::icd::Icd {
        let mut icd = crate::icd::Icd::default();
        let rows = crate::icd::parse_csv(csv, "test", &mut icd.skipped_unsupported).unwrap();
        for r in rows {
            icd.by_label.entry(r.label).or_insert(r);
        }
        icd
    }

    // Altitude (label 203 octal), BNR, MSB pos 28, Length 18, 1 ft/LSB.
    const ALT_CSV: &str = "V3;;;;;;;;;;;\n\
        Name;Unit;Comment;Label[oct];SDI;Ignore SSM;MSB pos (0 based);Length;Encoding;Enumdef;Coefficient 0;Coefficient 1\n\
        Altitude;ft;;203;;;28;18;BNR;;;1\n";

    #[test]
    fn decodes_known_altitude_with_normal_ssm() {
        let icd = icd_from(ALT_CSV);
        assert_eq!(icd.by_label.len(), 1);
        // SSM 0b11 = Normal Operation (valid); magnitude 10000 ft.
        let bytes = synthetic_ch10(&[make_word(0o203, 10_000, 0b11)]);
        let (total, samples) = collect_arinc429_samples(&bytes, &icd);
        assert_eq!(total, 1, "one 429 word present");
        assert_eq!(samples.len(), 1, "one valid sample");
        assert_eq!(samples[0].label, 0o203);
        assert!(
            (samples[0].value - 10_000.0).abs() < 1e-9,
            "value {}",
            samples[0].value
        );
    }

    #[test]
    fn skips_invalid_ssm_words() {
        let icd = icd_from(ALT_CSV);
        // SSM 0b00 = Failure Warning (invalid for BNR) -> dropped from samples.
        let bytes = synthetic_ch10(&[make_word(0o203, 5_000, 0b00)]);
        let (total, samples) = collect_arinc429_samples(&bytes, &icd);
        assert_eq!(total, 1);
        assert!(samples.is_empty(), "invalid-SSM word must be excluded");
    }

    #[test]
    fn ignores_labels_absent_from_icd() {
        let icd = icd_from(ALT_CSV);
        // Label 204 is not in the ICD; word counts toward total but yields no sample.
        let bytes = synthetic_ch10(&[make_word(0o204, 1_234, 0b11)]);
        let (total, samples) = collect_arinc429_samples(&bytes, &icd);
        assert_eq!(total, 1);
        assert!(samples.is_empty());
    }

    #[test]
    fn parses_bit_fields_and_resolution() {
        // Computed Air Speed: MSB 28, Length 15 -> msb 28, lsb 15; 0.0625 kt/LSB.
        let csv = "Name;Unit;Comment;Label[oct];SDI;Ignore SSM;MSB pos (0 based);Length;Encoding;Enumdef;Coefficient 0;Coefficient 1\n\
            Computed Air Speed;knots;;206;;;28;15;BNR;;;0.0625\n";
        let mut skipped = 0;
        let rows = crate::icd::parse_csv(csv, "test", &mut skipped).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, 0o206);
        assert_eq!(rows[0].def.msb, 28);
        assert_eq!(rows[0].def.lsb, 15);
        assert!((rows[0].def.resolution - 0.0625).abs() < 1e-12);
        assert_eq!(rows[0].unit, "knots");
    }

    #[test]
    fn skips_unsupported_encodings() {
        let csv = "Name;Unit;Comment;Label[oct];SDI;Ignore SSM;MSB pos (0 based);Length;Encoding;Enumdef;Coefficient 0;Coefficient 1\n\
            Greenwich Mean Time;hms;;150;;;28;19;BCD;;;1\n\
            Discrete Word;;;270;;;28;19;Disc;;;1\n";
        let mut skipped = 0;
        let rows = crate::icd::parse_csv(csv, "test", &mut skipped).unwrap();
        assert!(rows.is_empty());
        assert_eq!(skipped, 2);
    }

    #[test]
    fn csv_escape_quotes_only_when_needed() {
        assert_eq!(csv_escape("Altitude").as_ref(), "Altitude");
        assert_eq!(csv_escape("a,b").as_ref(), "\"a,b\"");
        assert_eq!(csv_escape("say \"hi\"").as_ref(), "\"say \"\"hi\"\"\"");
    }
}

#[cfg(test)]
mod replay_tests {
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
}
