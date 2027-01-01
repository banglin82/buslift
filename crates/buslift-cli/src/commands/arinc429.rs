//! ARINC 429 engineering decode and `.ch10` recording summary.

use anyhow::Context;
#[cfg(feature = "arinc429")]
use anyhow::bail;
use serde_json::json;

#[cfg(feature = "arinc429")]
use arinc_429::Label;

#[cfg(all(feature = "arinc429", feature = "arrow"))]
use super::EventTags;
use super::print_json;

/// Summarize a `.ch10` recording (§10.6.2): packet/channel counts, TMATS and
/// time-packet presence, sequence continuity, and the RTC time span.
pub fn ch10_info(path: &str, json_out: bool) -> anyhow::Result<()> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {path}"))?;
    let report = irig106::Ch10File::new(&bytes).scan();
    let span_ticks = report.rtc_span();
    // Each RTC tick is 100 ns (10 MHz, §11.2.1.1i).
    let span_ns = span_ticks.map(|t| t.saturating_mul(irig106::RTC_TICK_NANOS));

    if json_out {
        #[cfg_attr(not(feature = "arinc429"), allow(unused_mut))]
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
pub(crate) struct Arinc429Sample {
    /// Nanoseconds since the recording's first packet.
    #[cfg(feature = "arrow")]
    pub(crate) t_nanos: u64,
    pub(crate) t_s: f64,
    pub(crate) label: u8,
    pub(crate) value: f64,
}

/// Columnar output requested for `decode-arinc429`.
#[cfg(all(feature = "arinc429", feature = "arrow"))]
#[derive(Debug, Clone, Copy)]
pub enum ColumnarFormat {
    /// Zstd-compressed Parquet file.
    #[cfg(feature = "parquet")]
    Parquet,
    /// Arrow IPC file (stream on stdout when the path is `-`).
    #[cfg(feature = "arrow")]
    Arrow,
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
                    #[cfg(feature = "arrow")]
                    t_nanos,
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
/// with `--csv`, a JSON summary with `--json`, or a columnar file with
/// `--parquet` / `--arrow` (stamped with `--aircraft` / `--flight` when given).
#[cfg(feature = "arinc429")]
pub fn decode_arinc429(
    path: &str,
    icd_paths: &[String],
    csv_out: bool,
    json_out: bool,
    #[cfg(feature = "arrow")] columnar: Option<(ColumnarFormat, &str)>,
    #[cfg(feature = "arrow")] tags: EventTags<'_>,
) -> anyhow::Result<()> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {path}"))?;
    let icd = crate::icd::load_many(icd_paths)?;
    if icd.by_label.is_empty() {
        bail!("no usable (BNR/UBNR) parameters found in ICD file(s)");
    }

    let (total_words, samples) = collect_arinc429_samples(&bytes, &icd);

    #[cfg(feature = "arrow")]
    if let Some((format, out_path)) = columnar {
        match format {
            #[cfg(feature = "parquet")]
            ColumnarFormat::Parquet => {
                crate::arrow_export::write_arinc429_parquet(
                    out_path,
                    &samples,
                    &icd,
                    tags.aircraft,
                    tags.flight,
                )?;
            }
            #[cfg(feature = "arrow")]
            ColumnarFormat::Arrow => {
                crate::arrow_export::write_arinc429_arrow(
                    out_path,
                    &samples,
                    &icd,
                    tags.aircraft,
                    tags.flight,
                )?;
            }
        }
        eprintln!("wrote {out_path} ({} samples)", samples.len());
        return Ok(());
    }
    if csv_out {
        write_arinc429_csv(&samples, &icd);
    } else {
        summarize_arinc429(path, total_words, &samples, &icd, json_out);
    }
    Ok(())
}

/// Print the `t_s,label,param,value,unit` time series.
#[cfg(feature = "arinc429")]
fn write_arinc429_csv(samples: &[Arinc429Sample], icd: &crate::icd::Icd) {
    println!("t_s,label,param,value,unit");
    for s in samples {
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
}

/// Print the per-label summary (count/min/max/last), as JSON or a table.
#[cfg(feature = "arinc429")]
fn summarize_arinc429(
    path: &str,
    total_words: u64,
    samples: &[Arinc429Sample],
    icd: &crate::icd::Icd,
    json_out: bool,
) {
    let mut stats: std::collections::BTreeMap<u8, LabelStat> = std::collections::BTreeMap::new();
    for s in samples {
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
        return;
    }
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

    #[cfg(feature = "arrow")]
    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("buslift-{}-{name}", std::process::id()))
    }

    /// Decode a synthetic altitude recording into `out` and return the direct
    /// samples for comparison.
    #[cfg(feature = "arrow")]
    fn decode_altitude_to(
        out: &std::path::Path,
        format: ColumnarFormat,
        tags: EventTags<'_>,
    ) -> Vec<Arinc429Sample> {
        let ch10 = temp_path(&format!(
            "{}.ch10",
            out.file_name().unwrap().to_string_lossy()
        ));
        let icd_csv = ch10.with_extension("icd.csv");
        let bytes = synthetic_ch10(&[make_word(0o203, 10_000, 0b11)]);
        std::fs::write(&ch10, &bytes).unwrap();
        std::fs::write(&icd_csv, ALT_CSV).unwrap();
        let icd_paths = [icd_csv.to_str().unwrap().to_string()];
        let result = decode_arinc429(
            ch10.to_str().unwrap(),
            &icd_paths,
            false,
            false,
            Some((format, out.to_str().unwrap())),
            tags,
        );
        std::fs::remove_file(&ch10).ok();
        std::fs::remove_file(&icd_csv).ok();
        result.unwrap();
        collect_arinc429_samples(&bytes, &icd_from(ALT_CSV)).1
    }

    #[cfg(feature = "arrow")]
    fn assert_altitude_batch(
        batch: &arrow_array::RecordBatch,
        expected: &Arinc429Sample,
        tags: EventTags<'_>,
    ) {
        use arrow_array::Array;
        use arrow_array::cast::AsArray;
        use arrow_array::types::{Float64Type, UInt8Type, UInt64Type};

        assert_eq!(batch.schema(), crate::arrow_export::arinc429_schema());
        assert_eq!(batch.num_rows(), 1);
        let col = |name: &str| batch.column_by_name(name).unwrap();
        assert_eq!(
            col("timestamp_ns").as_primitive::<UInt64Type>().value(0),
            expected.t_nanos
        );
        assert!((col("t_s").as_primitive::<Float64Type>().value(0) - expected.t_s).abs() < 1e-12);
        assert_eq!(col("label").as_primitive::<UInt8Type>().value(0), 0o203);
        assert_eq!(col("label_octal").as_string::<i32>().value(0), "203");
        assert_eq!(col("param").as_string::<i32>().value(0), "Altitude");
        assert!((col("value").as_primitive::<Float64Type>().value(0) - 10_000.0).abs() < 1e-9);
        assert_eq!(col("unit").as_string::<i32>().value(0), "ft");
        for (name, tag) in [("aircraft_id", tags.aircraft), ("flight_id", tags.flight)] {
            let column = col(name).as_string::<i32>();
            match tag {
                Some(tag) => assert_eq!(column.value(0), tag),
                None => assert!(column.is_null(0), "{name} should be null"),
            }
        }
    }

    #[cfg(feature = "parquet")]
    #[test]
    fn decode_arinc429_writes_readable_parquet() {
        use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;

        let out = temp_path("alt.parquet");
        let tags = EventTags {
            aircraft: Some("tail-687"),
            flight: Some("sortie-01"),
        };
        let expected = decode_altitude_to(&out, ColumnarFormat::Parquet, tags);
        let reader = ParquetRecordBatchReaderBuilder::try_new(std::fs::File::open(&out).unwrap())
            .unwrap()
            .build()
            .unwrap();
        let batches: Vec<_> = reader.map(Result::unwrap).collect();
        std::fs::remove_file(&out).ok();
        assert_eq!(batches.len(), 1);
        assert_altitude_batch(&batches[0], &expected[0], tags);
    }

    #[cfg(feature = "arrow")]
    #[test]
    fn decode_arinc429_writes_readable_arrow_ipc() {
        let out = temp_path("alt.arrow");
        let tags = EventTags::default();
        let expected = decode_altitude_to(&out, ColumnarFormat::Arrow, tags);
        let reader =
            arrow_ipc::reader::FileReader::try_new(std::fs::File::open(&out).unwrap(), None)
                .unwrap();
        let batches: Vec<_> = reader.map(Result::unwrap).collect();
        std::fs::remove_file(&out).ok();
        assert_eq!(batches.len(), 1);
        assert_altitude_batch(&batches[0], &expected[0], tags);
    }

    #[test]
    fn csv_escape_quotes_only_when_needed() {
        assert_eq!(csv_escape("Altitude").as_ref(), "Altitude");
        assert_eq!(csv_escape("a,b").as_ref(), "\"a,b\"");
        assert_eq!(csv_escape("say \"hi\"").as_ref(), "\"say \"\"hi\"\"\"");
    }
}
