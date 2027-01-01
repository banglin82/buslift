//! Columnar (Arrow IPC / Parquet) export of decoded ARINC 429 engineering
//! samples.
//!
//! One row per valid decoded word, with the exact nanosecond offset, the
//! seconds offset used by `--csv`, the label (numeric and 3-digit octal), the
//! ICD parameter name, the scaled value, and its unit.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::Arc;

use anyhow::Context;
use arrow_array::builder::{Float64Builder, StringBuilder, UInt8Builder, UInt64Builder};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_ipc::writer::{FileWriter, StreamWriter};
use arrow_schema::{DataType, Field, Schema};

use crate::commands::Arinc429Sample;

/// Rows per record batch.
const CHUNK_ROWS: usize = 65_536;

/// Arrow schema of the decoded ARINC 429 time series: 7 non-null measurement
/// columns plus nullable `aircraft_id` / `flight_id` provenance columns.
pub fn arinc429_schema() -> Arc<Schema> {
    Arc::new(Schema::new(vec![
        Field::new("timestamp_ns", DataType::UInt64, false),
        Field::new("t_s", DataType::Float64, false),
        Field::new("label", DataType::UInt8, false),
        Field::new("label_octal", DataType::Utf8, false),
        Field::new("param", DataType::Utf8, false),
        Field::new("value", DataType::Float64, false),
        Field::new("unit", DataType::Utf8, false),
        Field::new("aircraft_id", DataType::Utf8, true),
        Field::new("flight_id", DataType::Utf8, true),
    ]))
}

fn build_batch(
    schema: &Arc<Schema>,
    chunk: &[Arinc429Sample],
    icd: &crate::icd::Icd,
    aircraft_id: Option<&str>,
    flight_id: Option<&str>,
) -> anyhow::Result<RecordBatch> {
    let mut timestamp_ns = UInt64Builder::with_capacity(chunk.len());
    let mut t_s = Float64Builder::with_capacity(chunk.len());
    let mut label = UInt8Builder::with_capacity(chunk.len());
    let mut label_octal = StringBuilder::new();
    let mut param = StringBuilder::new();
    let mut value = Float64Builder::with_capacity(chunk.len());
    let mut unit = StringBuilder::new();
    let mut aircraft = StringBuilder::new();
    let mut flight = StringBuilder::new();
    for s in chunk {
        // Labels in `samples` are present in `icd` by construction.
        let entry = &icd.by_label[&s.label];
        timestamp_ns.append_value(s.t_nanos);
        t_s.append_value(s.t_s);
        label.append_value(s.label);
        label_octal.append_value(format!("{:03o}", s.label));
        param.append_value(&entry.name);
        value.append_value(s.value);
        unit.append_value(&entry.unit);
        aircraft.append_option(aircraft_id);
        flight.append_option(flight_id);
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(timestamp_ns.finish()),
        Arc::new(t_s.finish()),
        Arc::new(label.finish()),
        Arc::new(label_octal.finish()),
        Arc::new(param.finish()),
        Arc::new(value.finish()),
        Arc::new(unit.finish()),
        Arc::new(aircraft.finish()),
        Arc::new(flight.finish()),
    ];
    Ok(RecordBatch::try_new(Arc::clone(schema), columns)?)
}

/// Write `samples` as Arrow IPC to `path`: the file format, or the stream
/// format on stdout when `path` is `-`. An empty `samples` still yields a
/// valid zero-row output carrying the schema. `aircraft_id` / `flight_id`
/// are stamped on every row when given.
pub fn write_arinc429_arrow(
    path: &str,
    samples: &[Arinc429Sample],
    icd: &crate::icd::Icd,
    aircraft_id: Option<&str>,
    flight_id: Option<&str>,
) -> anyhow::Result<()> {
    let schema = arinc429_schema();
    if path == "-" {
        let stdout = std::io::stdout();
        let mut writer = StreamWriter::try_new(BufWriter::new(stdout.lock()), &schema)?;
        for chunk in samples.chunks(CHUNK_ROWS) {
            writer.write(&build_batch(&schema, chunk, icd, aircraft_id, flight_id)?)?;
        }
        writer.into_inner()?.flush()?;
    } else {
        let file = File::create(path).with_context(|| format!("creating {path}"))?;
        let mut writer = FileWriter::try_new(BufWriter::new(file), &schema)?;
        for chunk in samples.chunks(CHUNK_ROWS) {
            writer.write(&build_batch(&schema, chunk, icd, aircraft_id, flight_id)?)?;
        }
        writer.into_inner()?.flush()?;
    }
    Ok(())
}

/// Write `samples` as a Zstd-compressed Parquet file at `path`.
#[cfg(feature = "parquet")]
pub fn write_arinc429_parquet(
    path: &str,
    samples: &[Arinc429Sample],
    icd: &crate::icd::Icd,
    aircraft_id: Option<&str>,
    flight_id: Option<&str>,
) -> anyhow::Result<()> {
    use parquet::arrow::ArrowWriter;
    use parquet::basic::{Compression, ZstdLevel};
    use parquet::file::properties::WriterProperties;

    let schema = arinc429_schema();
    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .build();
    let file = File::create(path).with_context(|| format!("creating {path}"))?;
    let mut writer = ArrowWriter::try_new(BufWriter::new(file), Arc::clone(&schema), Some(props))?;
    for chunk in samples.chunks(CHUNK_ROWS) {
        writer.write(&build_batch(&schema, chunk, icd, aircraft_id, flight_id)?)?;
    }
    writer.into_inner()?.flush()?;
    Ok(())
}
