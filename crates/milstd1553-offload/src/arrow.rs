//! Apache Arrow columnar output: a fully typed schema for
//! [`NormalizedEvent`], a record-batch builder, and an Arrow IPC (file or
//! stream) [`Sink`].
//!
//! The schema preserves every field of the normalized record: raw words are
//! kept verbatim as `List<UInt16>`, the command/status words are structs, and
//! validation findings are lists of structs. Plain `Utf8` is used for string
//! columns so IPC streams never need dictionary deltas (Parquet applies its
//! own dictionary + compression).

use std::fmt;
use std::io::Write;
use std::sync::Arc;

use arrow_array::builder::{
    ArrayBuilder, BooleanBuilder, Int64Builder, ListBuilder, StringBuilder, StructBuilder,
    UInt8Builder, UInt16Builder, UInt64Builder,
};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_ipc::writer::{FileWriter, StreamWriter};
use arrow_schema::{ArrowError, DataType, Field, Fields, Schema};
use milstd1553_core::TransmitReceive;

use crate::record::{FindingView, NormalizedEvent, SCHEMA_VERSION};
use crate::sink::{Sink, SinkError};

fn batch_err(e: &ArrowError) -> SinkError {
    SinkError::Permanent(format!("arrow batch error: {e}"))
}

fn item_field(data_type: DataType) -> Arc<Field> {
    Arc::new(Field::new("item", data_type, false))
}

fn command_fields() -> Fields {
    Fields::from(vec![
        Field::new("rt_address", DataType::UInt8, false),
        Field::new("tr", DataType::Utf8, false),
        Field::new("subaddress", DataType::UInt8, false),
        Field::new("count_or_mode", DataType::UInt8, false),
    ])
}

fn status_fields() -> Fields {
    Fields::from(vec![
        Field::new("rt_address", DataType::UInt8, false),
        Field::new("message_error", DataType::Boolean, false),
        Field::new("instrumentation", DataType::Boolean, false),
        Field::new("service_request", DataType::Boolean, false),
        Field::new("reserved", DataType::UInt8, false),
        Field::new("broadcast_command_received", DataType::Boolean, false),
        Field::new("busy", DataType::Boolean, false),
        Field::new("subsystem_flag", DataType::Boolean, false),
        Field::new("dynamic_bus_control_acceptance", DataType::Boolean, false),
        Field::new("terminal_flag", DataType::Boolean, false),
    ])
}

fn finding_fields() -> Fields {
    Fields::from(vec![
        Field::new("rule", DataType::Utf8, false),
        Field::new("paragraph", DataType::Utf8, false),
        Field::new("summary", DataType::Utf8, false),
        Field::new("detail", DataType::Int64, true),
    ])
}

fn finding_list_type() -> DataType {
    DataType::List(item_field(DataType::Struct(finding_fields())))
}

/// The Arrow schema of a [`NormalizedEvent`] row (19 columns), tagged with
/// `buslift.schema_version` metadata.
#[must_use]
pub fn normalized_event_schema() -> Arc<Schema> {
    let fields = vec![
        Field::new("schema_version", DataType::Utf8, false),
        Field::new("source", DataType::Utf8, false),
        Field::new("aircraft_id", DataType::Utf8, true),
        Field::new("flight_id", DataType::Utf8, true),
        Field::new("bus", DataType::Utf8, false),
        Field::new("timestamp_ns", DataType::UInt64, false),
        Field::new("event_type", DataType::Utf8, false),
        Field::new("message_type", DataType::Utf8, false),
        Field::new("rt_address", DataType::UInt8, false),
        Field::new("subaddress", DataType::UInt8, true),
        Field::new("direction", DataType::Utf8, false),
        Field::new("word_count", DataType::UInt8, true),
        Field::new(
            "raw_words",
            DataType::List(item_field(DataType::UInt16)),
            false,
        ),
        Field::new("command", DataType::Struct(command_fields()), false),
        Field::new("status", DataType::Struct(status_fields()), true),
        Field::new("data", DataType::List(item_field(DataType::UInt16)), false),
        Field::new("valid", DataType::Boolean, false),
        Field::new("validation_warnings", finding_list_type(), false),
        Field::new("validation_errors", finding_list_type(), false),
    ];
    let metadata: std::collections::HashMap<String, String> = std::iter::once((
        "buslift.schema_version".to_string(),
        SCHEMA_VERSION.to_string(),
    ))
    .collect();
    Arc::new(Schema::new_with_metadata(fields, metadata))
}

fn u16_list_builder() -> ListBuilder<UInt16Builder> {
    ListBuilder::new(UInt16Builder::new()).with_field(item_field(DataType::UInt16))
}

fn struct_builder(fields: Fields, children: Vec<Box<dyn ArrayBuilder>>) -> StructBuilder {
    StructBuilder::new(fields, children)
}

fn command_builder() -> StructBuilder {
    struct_builder(
        command_fields(),
        vec![
            Box::new(UInt8Builder::new()),
            Box::new(StringBuilder::new()),
            Box::new(UInt8Builder::new()),
            Box::new(UInt8Builder::new()),
        ],
    )
}

fn status_builder() -> StructBuilder {
    struct_builder(
        status_fields(),
        vec![
            Box::new(UInt8Builder::new()),
            Box::new(BooleanBuilder::new()),
            Box::new(BooleanBuilder::new()),
            Box::new(BooleanBuilder::new()),
            Box::new(UInt8Builder::new()),
            Box::new(BooleanBuilder::new()),
            Box::new(BooleanBuilder::new()),
            Box::new(BooleanBuilder::new()),
            Box::new(BooleanBuilder::new()),
            Box::new(BooleanBuilder::new()),
        ],
    )
}

fn findings_builder() -> ListBuilder<StructBuilder> {
    let values = struct_builder(
        finding_fields(),
        vec![
            Box::new(StringBuilder::new()),
            Box::new(StringBuilder::new()),
            Box::new(StringBuilder::new()),
            Box::new(Int64Builder::new()),
        ],
    );
    ListBuilder::new(values).with_field(item_field(DataType::Struct(finding_fields())))
}

fn child<T: ArrayBuilder>(b: &mut StructBuilder, i: usize) -> &mut T {
    b.field_builder::<T>(i)
        .expect("struct child builder type matches its schema field")
}

fn push_findings(list: &mut ListBuilder<StructBuilder>, findings: &[FindingView]) {
    for f in findings {
        let values = list.values();
        child::<StringBuilder>(values, 0).append_value(&f.rule);
        child::<StringBuilder>(values, 1).append_value(&f.paragraph);
        child::<StringBuilder>(values, 2).append_value(&f.summary);
        child::<Int64Builder>(values, 3).append_option(f.detail);
        values.append(true);
    }
    list.append(true);
}

/// Incrementally builds [`RecordBatch`]es of [`NormalizedEvent`] rows that
/// match [`normalized_event_schema`].
pub struct NormalizedEventBatchBuilder {
    schema: Arc<Schema>,
    rows: usize,
    schema_version: StringBuilder,
    source: StringBuilder,
    aircraft_id: StringBuilder,
    flight_id: StringBuilder,
    bus: StringBuilder,
    timestamp_ns: UInt64Builder,
    event_type: StringBuilder,
    message_type: StringBuilder,
    rt_address: UInt8Builder,
    subaddress: UInt8Builder,
    direction: StringBuilder,
    word_count: UInt8Builder,
    raw_words: ListBuilder<UInt16Builder>,
    command: StructBuilder,
    status: StructBuilder,
    data: ListBuilder<UInt16Builder>,
    valid: BooleanBuilder,
    warnings: ListBuilder<StructBuilder>,
    errors: ListBuilder<StructBuilder>,
}

impl fmt::Debug for NormalizedEventBatchBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NormalizedEventBatchBuilder")
            .field("rows", &self.rows)
            .finish_non_exhaustive()
    }
}

impl Default for NormalizedEventBatchBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl NormalizedEventBatchBuilder {
    /// An empty builder.
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(0)
    }

    /// An empty builder with room reserved for `capacity` rows.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let strings = || StringBuilder::with_capacity(capacity, capacity * 8);
        Self {
            schema: normalized_event_schema(),
            rows: 0,
            schema_version: strings(),
            source: strings(),
            aircraft_id: strings(),
            flight_id: strings(),
            bus: strings(),
            timestamp_ns: UInt64Builder::with_capacity(capacity),
            event_type: strings(),
            message_type: strings(),
            rt_address: UInt8Builder::with_capacity(capacity),
            subaddress: UInt8Builder::with_capacity(capacity),
            direction: strings(),
            word_count: UInt8Builder::with_capacity(capacity),
            raw_words: u16_list_builder(),
            command: command_builder(),
            status: status_builder(),
            data: u16_list_builder(),
            valid: BooleanBuilder::with_capacity(capacity),
            warnings: findings_builder(),
            errors: findings_builder(),
        }
    }

    /// Number of rows buffered since the last [`finish_batch`](Self::finish_batch).
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows
    }

    /// `true` when no rows are buffered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Append one event as a row.
    ///
    pub fn push(&mut self, event: &NormalizedEvent) {
        self.schema_version.append_value(&event.schema_version);
        self.source.append_value(&event.source);
        self.aircraft_id.append_option(event.aircraft_id.as_deref());
        self.flight_id.append_option(event.flight_id.as_deref());
        self.bus.append_value(&event.bus);
        self.timestamp_ns.append_value(event.timestamp_ns);
        self.event_type.append_value(&event.event_type);
        self.message_type.append_value(&event.message_type);
        self.rt_address.append_value(event.rt_address);
        self.subaddress.append_option(event.subaddress);
        self.direction.append_value(&event.direction);
        self.word_count.append_option(event.word_count);
        for w in event.raw_word_values() {
            self.raw_words.values().append_value(w);
        }
        self.raw_words.append(true);

        let c = &event.decoded.command;
        child::<UInt8Builder>(&mut self.command, 0).append_value(c.rt_address.value());
        child::<StringBuilder>(&mut self.command, 1).append_value(match c.tr {
            TransmitReceive::Receive => "receive",
            TransmitReceive::Transmit => "transmit",
        });
        child::<UInt8Builder>(&mut self.command, 2).append_value(c.subaddress.value());
        child::<UInt8Builder>(&mut self.command, 3).append_value(c.count_or_mode_field());
        self.command.append(true);

        let status = event.decoded.status;
        let st = &mut self.status;
        child::<UInt8Builder>(st, 0).append_value(status.map_or(0, |s| s.rt_address.value()));
        let flags = [
            status.is_some_and(|s| s.message_error),
            status.is_some_and(|s| s.instrumentation),
            status.is_some_and(|s| s.service_request),
        ];
        for (i, flag) in flags.into_iter().enumerate() {
            child::<BooleanBuilder>(st, i + 1).append_value(flag);
        }
        child::<UInt8Builder>(st, 4).append_value(status.map_or(0, |s| s.reserved));
        let flags = [
            status.is_some_and(|s| s.broadcast_command_received),
            status.is_some_and(|s| s.busy),
            status.is_some_and(|s| s.subsystem_flag),
            status.is_some_and(|s| s.dynamic_bus_control_acceptance),
            status.is_some_and(|s| s.terminal_flag),
        ];
        for (i, flag) in flags.into_iter().enumerate() {
            child::<BooleanBuilder>(st, i + 5).append_value(flag);
        }
        st.append(status.is_some());

        for d in &event.decoded.data {
            self.data.values().append_value(*d);
        }
        self.data.append(true);
        self.valid.append_value(event.validation.valid);
        push_findings(&mut self.warnings, &event.validation.warnings);
        push_findings(&mut self.errors, &event.validation.errors);
        self.rows += 1;
    }

    /// Finish the buffered rows into a [`RecordBatch`] and reset the builder.
    ///
    /// # Errors
    /// Returns [`SinkError::Permanent`] if the columns do not assemble into a
    /// batch matching the schema.
    pub fn finish_batch(&mut self) -> Result<RecordBatch, SinkError> {
        let columns: Vec<ArrayRef> = vec![
            Arc::new(self.schema_version.finish()),
            Arc::new(self.source.finish()),
            Arc::new(self.aircraft_id.finish()),
            Arc::new(self.flight_id.finish()),
            Arc::new(self.bus.finish()),
            Arc::new(self.timestamp_ns.finish()),
            Arc::new(self.event_type.finish()),
            Arc::new(self.message_type.finish()),
            Arc::new(self.rt_address.finish()),
            Arc::new(self.subaddress.finish()),
            Arc::new(self.direction.finish()),
            Arc::new(self.word_count.finish()),
            Arc::new(self.raw_words.finish()),
            Arc::new(self.command.finish()),
            Arc::new(self.status.finish()),
            Arc::new(self.data.finish()),
            Arc::new(self.valid.finish()),
            Arc::new(self.warnings.finish()),
            Arc::new(self.errors.finish()),
        ];
        self.rows = 0;
        RecordBatch::try_new(Arc::clone(&self.schema), columns).map_err(|e| batch_err(&e))
    }
}

/// Convert a slice of events into a single [`RecordBatch`].
///
/// # Errors
/// See [`NormalizedEventBatchBuilder::finish_batch`].
pub fn events_to_record_batch(events: &[NormalizedEvent]) -> Result<RecordBatch, SinkError> {
    let mut builder = NormalizedEventBatchBuilder::with_capacity(events.len());
    for event in events {
        builder.push(event);
    }
    builder.finish_batch()
}

/// Which Arrow IPC framing an [`ArrowIpcSink`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowIpcFormat {
    /// Arrow IPC file (random access; footer written on finish).
    File,
    /// Arrow IPC stream (sequential; end-of-stream marker on finish).
    Stream,
}

enum IpcWriter<W: Write> {
    File(FileWriter<W>),
    Stream(StreamWriter<W>),
}

impl<W: Write> IpcWriter<W> {
    fn write(&mut self, batch: &RecordBatch) -> Result<(), ArrowError> {
        match self {
            Self::File(w) => w.write(batch),
            Self::Stream(w) => w.write(batch),
        }
    }

    fn finish(&mut self) -> Result<(), ArrowError> {
        match self {
            Self::File(w) => w.finish(),
            Self::Stream(w) => w.finish(),
        }
    }

    fn get_mut(&mut self) -> &mut W {
        match self {
            Self::File(w) => w.get_mut(),
            Self::Stream(w) => w.get_mut(),
        }
    }

    fn into_inner(self) -> Result<W, ArrowError> {
        match self {
            Self::File(w) => w.into_inner(),
            Self::Stream(w) => w.into_inner(),
        }
    }
}

/// Writes events as Apache Arrow IPC record batches (file or stream format).
///
/// Rows are buffered and written as a record batch every `batch_size` events
/// (default 1024). [`Sink::flush`] writes any partial batch and flushes the
/// underlying writer but keeps the IPC container open, so periodic flushes
/// never prematurely finalize the output. Call [`ArrowIpcSink::finish`] to
/// write the footer / end-of-stream marker and observe any error; dropping the
/// sink finalizes best-effort.
///
/// The writer is not buffered internally; wrap files in a
/// [`std::io::BufWriter`].
pub struct ArrowIpcSink<W: Write> {
    writer: Option<IpcWriter<W>>,
    builder: NormalizedEventBatchBuilder,
    batch_size: usize,
}

impl<W: Write> fmt::Debug for ArrowIpcSink<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArrowIpcSink")
            .field(
                "format",
                &self.writer.as_ref().map(|w| match w {
                    IpcWriter::File(_) => ArrowIpcFormat::File,
                    IpcWriter::Stream(_) => ArrowIpcFormat::Stream,
                }),
            )
            .field("pending_rows", &self.builder.len())
            .field("batch_size", &self.batch_size)
            .finish_non_exhaustive()
    }
}

impl<W: Write> ArrowIpcSink<W> {
    const DEFAULT_BATCH_SIZE: usize = 1024;

    /// Create a sink writing the Arrow IPC *file* format.
    ///
    /// # Errors
    /// Returns a [`SinkError`] if the header cannot be written.
    pub fn try_new(writer: W) -> Result<Self, SinkError> {
        Self::try_new_file(writer)
    }

    /// Create a sink writing the Arrow IPC *file* format.
    ///
    /// # Errors
    /// Returns a [`SinkError`] if the header cannot be written.
    pub fn try_new_file(writer: W) -> Result<Self, SinkError> {
        let schema = normalized_event_schema();
        let inner = FileWriter::try_new(writer, &schema)
            .map_err(|e| SinkError::Permanent(format!("arrow ipc: {e}")))?;
        Ok(Self::from_writer(IpcWriter::File(inner)))
    }

    /// Create a sink writing the Arrow IPC *stream* format.
    ///
    /// # Errors
    /// Returns a [`SinkError`] if the schema message cannot be written.
    pub fn try_new_stream(writer: W) -> Result<Self, SinkError> {
        let schema = normalized_event_schema();
        let inner = StreamWriter::try_new(writer, &schema)
            .map_err(|e| SinkError::Permanent(format!("arrow ipc: {e}")))?;
        Ok(Self::from_writer(IpcWriter::Stream(inner)))
    }

    fn from_writer(writer: IpcWriter<W>) -> Self {
        Self {
            writer: Some(writer),
            builder: NormalizedEventBatchBuilder::with_capacity(Self::DEFAULT_BATCH_SIZE),
            batch_size: Self::DEFAULT_BATCH_SIZE,
        }
    }

    /// Set the number of rows per record batch (minimum 1).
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
            .ok_or_else(|| SinkError::Permanent("arrow ipc sink already finished".into()))?;
        writer
            .write(&batch)
            .map_err(|e| SinkError::Permanent(format!("arrow ipc write: {e}")))
    }

    /// Write pending rows, finalize the IPC footer / end-of-stream marker, and
    /// return the underlying writer.
    ///
    /// # Errors
    /// Returns a [`SinkError`] if writing or finalizing fails.
    pub fn finish(mut self) -> Result<W, SinkError> {
        self.write_pending()?;
        let writer = self
            .writer
            .take()
            .ok_or_else(|| SinkError::Permanent("arrow ipc sink already finished".into()))?;
        writer
            .into_inner()
            .map_err(|e| SinkError::Permanent(format!("arrow ipc finish: {e}")))
    }
}

impl<W: Write> Sink for ArrowIpcSink<W> {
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
            writer
                .get_mut()
                .flush()
                .map_err(|e| SinkError::Transient(e.to_string()))?;
        }
        Ok(())
    }
}

impl<W: Write> Drop for ArrowIpcSink<W> {
    fn drop(&mut self) {
        if self.writer.is_some() {
            let _ = self.write_pending();
            if let Some(mut writer) = self.writer.take() {
                let _ = writer.finish();
                let _ = writer.get_mut().flush();
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use milstd1553_core::{
        BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord,
        Subaddress, Timestamp, TimestampedMessage, TransmitReceive,
    };
    use milstd1553_validate::validate_message;

    use crate::record::NormalizedEvent;

    /// A cloneable in-memory writer whose bytes outlive the sink that owns it.
    #[derive(Clone, Default)]
    pub(crate) struct SharedBuf(pub(crate) Arc<Mutex<Vec<u8>>>);

    impl Write for SharedBuf {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A valid BC-to-RT event with a status word, on RT `rt`.
    pub(crate) fn valid_event(rt: u8, i: u64) -> NormalizedEvent {
        let addr = RemoteTerminalAddress::new(rt).unwrap();
        let cmd = CommandWord::new(
            addr,
            TransmitReceive::Receive,
            Subaddress::new(12).unwrap(),
            2,
        )
        .unwrap();
        let mut status = StatusWord::nominal(addr);
        status.busy = i.is_multiple_of(2);
        let message = Message::new(MessageType::BcToRt, cmd)
            .with_status(status)
            .with_data(vec![DataWord::new(0x1111), DataWord::new(0xBEEF)]);
        let report = validate_message(&message);
        NormalizedEvent::from_message(
            "test",
            &TimestampedMessage {
                message,
                timestamp: Timestamp::from_nanos(i * 1_000),
                bus: BusId::A,
            },
            &report,
        )
    }

    /// An incomplete message (no status, missing data) that fails validation.
    pub(crate) fn invalid_event(rt: u8, i: u64) -> NormalizedEvent {
        let addr = RemoteTerminalAddress::new(rt).unwrap();
        let cmd = CommandWord::new(
            addr,
            TransmitReceive::Receive,
            Subaddress::new(1).unwrap(),
            2,
        )
        .unwrap();
        let message = Message::new(MessageType::BcToRt, cmd);
        let report = validate_message(&message);
        NormalizedEvent::from_message(
            "test",
            &TimestampedMessage {
                message,
                timestamp: Timestamp::from_nanos(i * 1_000),
                bus: BusId::B,
            },
            &report,
        )
    }

    /// A mixed set: valid/invalid, with/without status, and findings with
    /// both `Some` and `None` detail.
    pub(crate) fn sample_events(n: u64) -> Vec<NormalizedEvent> {
        (0..n)
            .map(|i| {
                let rt = u8::try_from(i % 4 + 1).unwrap();
                let mut ev = if i % 3 == 2 {
                    invalid_event(rt, i)
                } else {
                    valid_event(rt, i)
                };
                if i % 2 == 0 {
                    ev = ev.with_aircraft_id(format!("tail-{}", 680 + i));
                }
                if i % 3 == 0 {
                    ev = ev.with_flight_id("sortie-01");
                }
                if i % 5 == 0 {
                    ev.validation.warnings.push(crate::record::FindingView {
                        rule: "Synthetic".into(),
                        paragraph: "§0".into(),
                        summary: "synthetic warning".into(),
                        detail: Some(-7),
                    });
                    ev.validation.warnings.push(crate::record::FindingView {
                        rule: "SyntheticNoDetail".into(),
                        paragraph: "§0".into(),
                        summary: "synthetic warning".into(),
                        detail: None,
                    });
                }
                ev
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use arrow_array::Array;
    use arrow_array::cast::AsArray;
    use arrow_array::types::{UInt8Type, UInt16Type, UInt64Type};
    use arrow_ipc::reader::{FileReader, StreamReader};

    use super::test_util::{SharedBuf, invalid_event, sample_events, valid_event};
    use super::*;
    use crate::route::{RouterSink, StreamKey};

    fn read_file(bytes: Vec<u8>) -> Vec<RecordBatch> {
        FileReader::try_new(Cursor::new(bytes), None)
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn read_stream(bytes: Vec<u8>) -> Vec<RecordBatch> {
        StreamReader::try_new(Cursor::new(bytes), None)
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn assert_matches(batches: &[RecordBatch], events: &[NormalizedEvent]) {
        let expected = events_to_record_batch(events).unwrap();
        let mut offset = 0;
        for batch in batches {
            assert_eq!(batch.schema(), normalized_event_schema());
            let slice = expected.slice(offset, batch.num_rows());
            assert_eq!(batch.columns(), slice.columns());
            offset += batch.num_rows();
        }
        assert_eq!(offset, events.len());
    }

    #[test]
    fn schema_has_expected_shape_and_metadata() {
        let schema = normalized_event_schema();
        assert_eq!(schema.fields().len(), 19);
        assert_eq!(
            schema
                .metadata()
                .get("buslift.schema_version")
                .map(String::as_str),
            Some(SCHEMA_VERSION)
        );
        assert!(schema.field_with_name("subaddress").unwrap().is_nullable());
        assert!(schema.field_with_name("status").unwrap().is_nullable());
        assert!(!schema.field_with_name("command").unwrap().is_nullable());
    }

    #[test]
    fn batch_preserves_values_status_and_findings() {
        let mut events = vec![valid_event(3, 0), invalid_event(5, 1)];
        events[0].validation.warnings.push(FindingView {
            rule: "R".into(),
            paragraph: "P".into(),
            summary: "S".into(),
            detail: Some(42),
        });
        events[0] = events[0]
            .clone()
            .with_aircraft_id("tail-687")
            .with_flight_id("f-1");
        let batch = events_to_record_batch(&events).unwrap();
        assert_eq!(batch.num_rows(), 2);
        let aircraft = batch
            .column_by_name("aircraft_id")
            .unwrap()
            .as_string::<i32>();
        assert_eq!(aircraft.value(0), "tail-687");
        assert!(aircraft.is_null(1));
        let flight = batch
            .column_by_name("flight_id")
            .unwrap()
            .as_string::<i32>();
        assert_eq!(flight.value(0), "f-1");
        assert!(flight.is_null(1));

        let ts = batch
            .column_by_name("timestamp_ns")
            .unwrap()
            .as_primitive::<UInt64Type>();
        assert_eq!(ts.values(), &[0, 1_000]);
        let rt = batch
            .column_by_name("rt_address")
            .unwrap()
            .as_primitive::<UInt8Type>();
        assert_eq!(rt.values(), &[3, 5]);

        let raw = batch.column_by_name("raw_words").unwrap().as_list::<i32>();
        let first = raw.value(0);
        let first = first.as_primitive::<UInt16Type>();
        assert_eq!(first.len(), events[0].raw_words.len());
        assert_eq!(first.value(0), events[0].raw_word_values().next().unwrap());

        let status = batch.column_by_name("status").unwrap().as_struct();
        assert!(status.is_valid(0));
        assert!(status.is_null(1));

        let valid = batch.column_by_name("valid").unwrap().as_boolean();
        assert!(valid.value(0));
        assert!(!valid.value(1));

        let warnings = batch
            .column_by_name("validation_warnings")
            .unwrap()
            .as_list::<i32>();
        assert_eq!(warnings.value(0).len(), 1);
        let finding = warnings.value(0);
        let finding = finding.as_struct();
        assert_eq!(
            finding
                .column_by_name("detail")
                .unwrap()
                .as_primitive::<arrow_array::types::Int64Type>()
                .value(0),
            42
        );
        let errors = batch
            .column_by_name("validation_errors")
            .unwrap()
            .as_list::<i32>();
        assert_eq!(errors.value(0).len(), 0);
        assert!(!errors.value(1).is_empty());
    }

    #[test]
    fn builder_resets_after_finish() {
        let mut b = NormalizedEventBatchBuilder::new();
        assert!(b.is_empty());
        b.push(&valid_event(1, 0));
        assert_eq!(b.len(), 1);
        assert_eq!(b.finish_batch().unwrap().num_rows(), 1);
        assert!(b.is_empty());
        b.push(&invalid_event(1, 1));
        let batch = b.finish_batch().unwrap();
        assert_eq!(batch.num_rows(), 1);
        assert!(batch.column_by_name("status").unwrap().is_null(0));
    }

    #[test]
    fn file_round_trip_with_multiple_batches() {
        let events = sample_events(10);
        let mut sink = ArrowIpcSink::try_new_file(Vec::new())
            .unwrap()
            .with_batch_size(4);
        for e in &events {
            sink.send(e).unwrap();
        }
        let bytes = sink.finish().unwrap();
        let batches = read_file(bytes);
        assert_eq!(batches.len(), 3);
        assert_matches(&batches, &events);
    }

    #[test]
    fn stream_round_trip() {
        let events = sample_events(7);
        let mut sink = ArrowIpcSink::try_new_stream(Vec::new())
            .unwrap()
            .with_batch_size(3);
        for e in &events {
            sink.send(e).unwrap();
        }
        let bytes = sink.finish().unwrap();
        assert_matches(&read_stream(bytes), &events);
    }

    #[test]
    fn flush_does_not_close_the_container() {
        let events = sample_events(6);
        let mut sink = ArrowIpcSink::try_new(Vec::new()).unwrap();
        for (i, e) in events.iter().enumerate() {
            sink.send(e).unwrap();
            if i % 2 == 1 {
                sink.flush().unwrap();
            }
        }
        let bytes = sink.finish().unwrap();
        let batches = read_file(bytes);
        assert_eq!(batches.len(), 3);
        assert_matches(&batches, &events);
    }

    #[test]
    fn drop_finalizes_output() {
        let events = sample_events(5);
        let shared = SharedBuf::default();
        {
            let mut sink: Box<dyn Sink> =
                Box::new(ArrowIpcSink::try_new_file(shared.clone()).unwrap());
            for e in &events {
                sink.send(e).unwrap();
            }
        }
        let bytes = shared.0.lock().unwrap().clone();
        assert_matches(&read_file(bytes), &events);
    }

    #[test]
    fn empty_sink_writes_valid_zero_row_outputs() {
        let bytes = ArrowIpcSink::try_new_file(Vec::new())
            .unwrap()
            .finish()
            .unwrap();
        let batches = read_file(bytes);
        assert_eq!(batches.iter().map(RecordBatch::num_rows).sum::<usize>(), 0);
        let reader = FileReader::try_new(
            Cursor::new(
                ArrowIpcSink::try_new_file(Vec::new())
                    .unwrap()
                    .finish()
                    .unwrap(),
            ),
            None,
        )
        .unwrap();
        assert_eq!(reader.schema(), normalized_event_schema());

        let bytes = ArrowIpcSink::try_new_stream(Vec::new())
            .unwrap()
            .finish()
            .unwrap();
        assert_eq!(read_stream(bytes).len(), 0);
    }

    #[test]
    fn routes_into_separate_arrow_files() {
        let events = sample_events(8);
        let mut router = RouterSink::by(StreamKey::RtAddress, |_| {
            ArrowIpcSink::try_new_file(Vec::new())
        });
        for e in &events {
            router.send(e).unwrap();
        }
        let by_rt = router.into_routes();
        assert_eq!(by_rt.len(), 4);
        for (key, sink) in by_rt {
            let bytes = sink.finish().unwrap();
            let expected: Vec<_> = events
                .iter()
                .filter(|e| e.rt_address.to_string() == key)
                .cloned()
                .collect();
            assert_matches(&read_file(bytes), &expected);
        }
    }
}
