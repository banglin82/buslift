//! Apache Parquet [`Sink`] for [`NormalizedEvent`], Zstd-compressed by default.
//!
//! Rows use the same typed schema as the Arrow IPC sink
//! ([`normalized_event_schema`]).

use std::fmt;
use std::io::Write;

use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::errors::ParquetError;
use parquet::file::properties::WriterProperties;

use crate::arrow::{NormalizedEventBatchBuilder, normalized_event_schema};
use crate::record::NormalizedEvent;
use crate::sink::{Sink, SinkError};

fn parquet_err(context: &str, e: &ParquetError) -> SinkError {
    SinkError::Permanent(format!("parquet {context}: {e}"))
}

/// Writes events to a Parquet file, one row group per `batch_size` rows
/// (default 4096).
///
/// [`Sink::flush`] writes any partial batch as a row group and flushes the
/// underlying writer while keeping the file open for further rows. Call
/// [`ParquetSink::finish`] to write the footer and observe any error; dropping
/// the sink finalizes the file best-effort.
pub struct ParquetSink<W: Write + Send> {
    writer: Option<ArrowWriter<W>>,
    builder: NormalizedEventBatchBuilder,
    batch_size: usize,
}

impl<W: Write + Send> fmt::Debug for ParquetSink<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParquetSink")
            .field("open", &self.writer.is_some())
            .field("pending_rows", &self.builder.len())
            .field("batch_size", &self.batch_size)
            .finish_non_exhaustive()
    }
}

impl<W: Write + Send> ParquetSink<W> {
    const DEFAULT_BATCH_SIZE: usize = 4096;

    /// Create a sink with Zstd compression.
    ///
    /// # Errors
    /// Returns a [`SinkError`] if the Parquet header cannot be written.
    pub fn try_new(writer: W) -> Result<Self, SinkError> {
        let props = WriterProperties::builder()
            .set_compression(Compression::ZSTD(ZstdLevel::default()))
            .build();
        Self::try_with_properties(writer, props)
    }

    /// Create a sink with custom [`WriterProperties`].
    ///
    /// # Errors
    /// Returns a [`SinkError`] if the Parquet header cannot be written.
    pub fn try_with_properties(writer: W, props: WriterProperties) -> Result<Self, SinkError> {
        let arrow_writer = ArrowWriter::try_new(writer, normalized_event_schema(), Some(props))
            .map_err(|e| parquet_err("init", &e))?;
        Ok(Self {
            writer: Some(arrow_writer),
            builder: NormalizedEventBatchBuilder::with_capacity(Self::DEFAULT_BATCH_SIZE),
            batch_size: Self::DEFAULT_BATCH_SIZE,
        })
    }

    /// Set the number of rows per row group write (minimum 1).
    #[must_use]
    pub fn with_batch_size(mut self, batch_size: usize) -> Self {
        self.batch_size = batch_size.max(1);
        self
    }

    fn write_pending(&mut self) -> Result<(), SinkError> {
        if self.builder.is_empty() {
            return Ok(());
        }
        let batch = self.builder.finish_batch()?;
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| SinkError::Permanent("parquet sink already finished".into()))?;
        writer.write(&batch).map_err(|e| parquet_err("write", &e))
    }

    /// Write pending rows, write the Parquet footer, and return the
    /// underlying writer.
    ///
    /// # Errors
    /// Returns a [`SinkError`] if writing or finalizing fails.
    pub fn finish(mut self) -> Result<W, SinkError> {
        self.write_pending()?;
        let writer = self
            .writer
            .take()
            .ok_or_else(|| SinkError::Permanent("parquet sink already finished".into()))?;
        writer.into_inner().map_err(|e| parquet_err("finish", &e))
    }
}

impl<W: Write + Send> Sink for ParquetSink<W> {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        self.builder.push(event);
        if self.builder.len() >= self.batch_size {
            self.write_pending()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        self.write_pending()?;
        if let Some(writer) = self.writer.as_mut() {
            writer.flush().map_err(|e| parquet_err("flush", &e))?;
            writer
                .inner_mut()
                .flush()
                .map_err(|e| SinkError::Transient(e.to_string()))?;
        }
        Ok(())
    }
}

impl<W: Write + Send> Drop for ParquetSink<W> {
    fn drop(&mut self) {
        if self.writer.is_some() {
            let _ = self.write_pending();
            if let Some(writer) = self.writer.take() {
                let _ = writer.close();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use arrow_array::Array;
    use arrow_array::RecordBatch;
    use arrow_array::cast::AsArray;
    use bytes::Bytes;
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    use parquet::file::reader::{FileReader, SerializedFileReader};

    use super::*;
    use crate::arrow::events_to_record_batch;
    use crate::arrow::test_util::{SharedBuf, sample_events};
    use crate::route::{RouterSink, StreamKey};

    fn read(bytes: Vec<u8>) -> (Vec<RecordBatch>, usize) {
        let bytes = Bytes::from(bytes);
        let row_groups = SerializedFileReader::new(bytes.clone())
            .unwrap()
            .metadata()
            .num_row_groups();
        let batches = ParquetRecordBatchReaderBuilder::try_new(bytes)
            .unwrap()
            .build()
            .unwrap()
            .map(Result::unwrap)
            .collect();
        (batches, row_groups)
    }

    fn assert_matches(batches: &[RecordBatch], events: &[NormalizedEvent]) {
        let expected = events_to_record_batch(events).unwrap();
        let mut offset = 0;
        for batch in batches {
            let slice = expected.slice(offset, batch.num_rows());
            assert_eq!(batch.columns(), slice.columns());
            offset += batch.num_rows();
        }
        assert_eq!(offset, events.len());
    }

    #[test]
    fn zstd_round_trip() {
        let events = sample_events(10);
        let mut sink = ParquetSink::try_new(Vec::new()).unwrap();
        for e in &events {
            sink.send(e).unwrap();
        }
        let bytes = sink.finish().unwrap();
        let reader = SerializedFileReader::new(Bytes::from(bytes.clone())).unwrap();
        let codec = reader.metadata().row_group(0).column(0).compression();
        assert!(matches!(codec, Compression::ZSTD(_)), "{codec:?}");
        let (batches, row_groups) = read(bytes);
        assert_eq!(row_groups, 1);
        assert_matches(&batches, &events);
        let aircraft = batches[0]
            .column_by_name("aircraft_id")
            .unwrap()
            .as_string::<i32>();
        assert_eq!(aircraft.value(0), "tail-680");
        assert!(aircraft.is_null(1));
        let flight = batches[0]
            .column_by_name("flight_id")
            .unwrap()
            .as_string::<i32>();
        assert_eq!(flight.value(0), "sortie-01");
        assert!(flight.is_null(1));
    }

    #[test]
    fn multiple_batches_and_flush_keep_file_open() {
        let events = sample_events(10);
        let mut sink = ParquetSink::try_new(Vec::new()).unwrap().with_batch_size(4);
        for (i, e) in events.iter().enumerate() {
            sink.send(e).unwrap();
            if i == 5 {
                sink.flush().unwrap();
            }
        }
        let (batches, row_groups) = read(sink.finish().unwrap());
        assert_eq!(row_groups, 2);
        assert_matches(&batches, &events);
    }

    #[test]
    fn drop_finalizes_the_footer() {
        let events = sample_events(5);
        let shared = SharedBuf::default();
        {
            let mut sink: Box<dyn Sink> = Box::new(ParquetSink::try_new(shared.clone()).unwrap());
            for e in &events {
                sink.send(e).unwrap();
            }
        }
        let bytes = shared.0.lock().unwrap().clone();
        assert_matches(&read(bytes).0, &events);
    }

    #[test]
    fn empty_sink_writes_a_valid_zero_row_file() {
        let bytes = ParquetSink::try_new(Vec::new()).unwrap().finish().unwrap();
        let (batches, row_groups) = read(bytes);
        assert_eq!(row_groups, 0);
        assert_eq!(batches.len(), 0);
    }

    #[test]
    fn routes_into_separate_parquet_files() {
        let events = sample_events(8);
        let mut router = RouterSink::by(StreamKey::RtAddress, |_| ParquetSink::try_new(Vec::new()));
        for e in &events {
            router.send(e).unwrap();
        }
        let by_rt = router.into_routes();
        assert_eq!(by_rt.len(), 4);
        for (key, sink) in by_rt {
            let expected: Vec<_> = events
                .iter()
                .filter(|e| e.rt_address.to_string() == key)
                .cloned()
                .collect();
            assert_matches(&read(sink.finish().unwrap()).0, &expected);
        }
    }
}
