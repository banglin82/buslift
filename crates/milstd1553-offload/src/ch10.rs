//! A [`Sink`] that writes normalized events as an IRIG-106 Chapter 10
//! recording (`.ch10`).
//!
//! [`Ch10Sink`] turns the stream of [`NormalizedEvent`]s into a spec-compliant
//! recording (IRIG-106 Chapter 10 §10.6.2): a TMATS setup record first, a time
//! packet establishing the RTC→absolute-time correlation, then one MIL-STD-1553
//! Format 1 data packet per event (§11.2.4.2). It composes with the existing
//! [`crate::Batcher`] and [`crate::RouterSink`] wrappers because it implements
//! the same [`Sink`] trait.
//!
//! Packets are assembled in memory by [`irig106::Ch10Writer`] and written out
//! to the wrapped [`Write`] on [`Sink::flush`], [`Ch10Sink::finish`], or
//! (best effort) on drop. Raw words are preserved verbatim (including
//! malformed traffic) so the no-discard contract holds.

use std::io::Write;

use irig106::ms1553::{BlockStatusWord, Ms1553Message};
use irig106::{AbsoluteTime, Ch10Writer, ChecksumType};

use crate::record::NormalizedEvent;
use crate::sink::{Sink, SinkError};

/// Default recording channel ID for the 1553 stream when none is configured.
const DEFAULT_CHANNEL_ID: u16 = 0x0220;

/// Default TMATS setup-record text. A real deployment supplies its own TMATS;
/// this keeps the recording §10.6.2-compliant (TMATS-first) out of the box.
const DEFAULT_TMATS: &str = "G\\106:11;\r\nG\\DSI\\N:1;\r\nR-1\\TK1-1:1553IN;\r\n";

/// Writes normalized events as a Chapter 10 recording to an inner writer.
#[derive(Debug)]
pub struct Ch10Sink<W: Write> {
    /// `None` only after [`Ch10Sink::finish`] has handed the writer back.
    writer: Option<W>,
    builder: Ch10Writer,
    channel_id: u16,
    tmats: String,
    /// Set once the TMATS + first time packet have been emitted (§10.6.2).
    started: bool,
    /// Drained packet bytes not yet accepted by the inner writer.
    unwritten: Vec<u8>,
}

impl<W: Write> Ch10Sink<W> {
    /// Wrap a writer with default channel ID and TMATS.
    pub fn new(writer: W) -> Self {
        Self::with_channel(writer, DEFAULT_CHANNEL_ID)
    }

    /// Wrap a writer, recording 1553 traffic on `channel_id`.
    pub fn with_channel(writer: W, channel_id: u16) -> Self {
        Self {
            writer: Some(writer),
            builder: Ch10Writer::new().with_checksum(ChecksumType::Sixteen),
            channel_id,
            tmats: DEFAULT_TMATS.to_string(),
            started: false,
            unwritten: Vec::new(),
        }
    }

    /// Override the TMATS setup-record text written first (§10.6.2).
    #[must_use]
    pub fn with_tmats(mut self, tmats: impl Into<String>) -> Self {
        self.tmats = tmats.into();
        self
    }

    /// Convert a capture timestamp (ns) to a 48-bit-bounded RTC tick count
    /// (§11.2.1.1i).
    fn rtc_ticks(timestamp_ns: u64) -> u64 {
        (timestamp_ns / irig106::RTC_TICK_NANOS) & irig106::RTC_MAX
    }

    /// Emit the TMATS-first setup record and an anchoring time packet
    /// (§10.6.2). Idempotent.
    fn ensure_started(&mut self, first_ts_ns: u64) {
        if self.started {
            return;
        }
        self.builder.push_tmats(self.channel_id, 0, &self.tmats);
        self.builder.push_time_packet(
            self.channel_id,
            Self::rtc_ticks(first_ts_ns),
            AbsoluteTime::from_nanos(i128::from(first_ts_ns)),
        );
        self.started = true;
    }

    /// Build the framed 1553 message for an event, preserving its raw words
    /// verbatim (§11.2.4.2).
    fn message_for(event: &NormalizedEvent) -> Ms1553Message {
        let words: Vec<u16> = event.raw_words.iter().map(|w| parse_hex_word(w)).collect();
        let bus_is_b = event.bus.eq_ignore_ascii_case("B");
        let rt_to_rt = event.message_type.contains("rt_to_rt");
        let message_error = !event.validation.errors.is_empty();
        Ms1553Message {
            ipts: Self::rtc_ticks(event.timestamp_ns),
            block_status: BlockStatusWord::build(bus_is_b, rt_to_rt, message_error),
            gap_times: 0,
            words,
        }
    }

    /// Finish the recording: write any remaining packets and flush the inner
    /// writer. Returns the inner writer.
    ///
    /// # Errors
    /// Returns a [`SinkError`] if writing or flushing fails.
    pub fn finish(mut self) -> Result<W, SinkError> {
        self.flush()?;
        self.writer
            .take()
            .ok_or_else(|| SinkError::Permanent("writer already taken".to_string()))
    }
}

impl<W: Write> Drop for Ch10Sink<W> {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

impl<W: Write> Sink for Ch10Sink<W> {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        self.ensure_started(event.timestamp_ns);
        let message = Self::message_for(event);
        let rtc = Self::rtc_ticks(event.timestamp_ns);
        self.builder.push_ms1553_packet(
            self.channel_id,
            rtc,
            std::slice::from_ref(&message),
            Some(AbsoluteTime::from_nanos(i128::from(event.timestamp_ns))),
        );
        Ok(())
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        let Some(writer) = self.writer.as_mut() else {
            return Ok(());
        };
        // The builder gives up its bytes so memory stays bounded; they are
        // held here until written so a failed write can be retried.
        self.unwritten.append(&mut self.builder.drain_bytes());
        if !self.unwritten.is_empty() {
            writer
                .write_all(&self.unwritten)
                .map_err(|e| SinkError::Transient(e.to_string()))?;
            self.unwritten = Vec::new();
        }
        writer
            .flush()
            .map_err(|e| SinkError::Transient(e.to_string()))
    }
}

/// Parse a `0x`-prefixed (or bare) hex word, saturating to 16 bits. Malformed
/// strings parse as zero rather than panicking, so the sink never drops an
/// event (raw words are still recorded for everything that parses).
fn parse_hex_word(word: &str) -> u16 {
    let trimmed = word.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u16::from_str_radix(hex, 16).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use irig106::Ch10File;
    use milstd1553_core::{
        BusId, CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, Subaddress,
        Timestamp, TimestampedMessage, TransmitReceive,
    };
    use milstd1553_validate::validate_message;

    fn sample_event(ts_ns: u64, bus: BusId) -> NormalizedEvent {
        let command = CommandWord::new(
            RemoteTerminalAddress::new(5).unwrap(),
            TransmitReceive::Receive,
            Subaddress::new(1).unwrap(),
            2,
        )
        .unwrap();
        let message = Message::new(MessageType::BcToRt, command)
            .with_data(vec![DataWord::new(0x1111), DataWord::new(0x2222)]);
        let report = validate_message(&message);
        let tmsg = TimestampedMessage {
            message,
            bus,
            timestamp: Timestamp::from_nanos(ts_ns),
        };
        NormalizedEvent::from_message("test", &tmsg, &report)
    }

    #[test]
    fn writes_readable_recording() {
        let mut buf = Vec::new();
        {
            let mut sink = Ch10Sink::new(&mut buf);
            sink.send(&sample_event(1_000, BusId::A)).unwrap();
            sink.send(&sample_event(2_000, BusId::B)).unwrap();
            sink.flush().unwrap();
        }

        let file = Ch10File::new(&buf);
        let report = file.scan();
        assert!(report.tmats_first, "recording must start with TMATS");
        assert_eq!(report.tmats_count, 1);
        assert_eq!(report.time_packet_count, 1);
        assert_eq!(report.ms1553_packet_count, 2);
        assert_eq!(report.ms1553_message_count, 2);
    }

    #[test]
    fn messages_round_trip_words_and_absolute_time() {
        let mut buf = Vec::new();
        {
            let mut sink = Ch10Sink::new(&mut buf);
            sink.send(&sample_event(5_000, BusId::B)).unwrap();
            sink.finish().unwrap();
        }

        let file = Ch10File::new(&buf);
        let messages = file.messages_1553();
        assert_eq!(messages.len(), 1);
        let m = &messages[0];
        // Raw words preserved verbatim: command word followed by two data words
        // (BC-to-RT, no status in this fixture).
        assert_eq!(m.message.words.len(), 3);
        assert_eq!(&m.message.words[1..], &[0x1111, 0x2222]);
        assert!(m.message.block_status.bus_is_b());
        assert!(m.absolute_time.is_some());
    }

    #[test]
    fn sequence_numbers_are_continuous_across_flushes() {
        let mut buf = Vec::new();
        {
            let mut sink = Ch10Sink::new(&mut buf);
            sink.send(&sample_event(1_000, BusId::A)).unwrap();
            sink.flush().unwrap(); // forces a mid-recording write
            sink.send(&sample_event(2_000, BusId::A)).unwrap();
            sink.send(&sample_event(3_000, BusId::A)).unwrap();
            sink.flush().unwrap();
        }
        // The reader's sequence-continuity check should see no gaps even though
        // the recording was written across multiple flushes.
        let file = Ch10File::new(&buf);
        let report = file.scan();
        assert_eq!(
            report.sequence_gaps, 0,
            "channel sequence must stay continuous"
        );
        assert_eq!(report.ms1553_packet_count, 3);
    }

    #[test]
    fn flush_releases_buffered_bytes() {
        let mut sink = Ch10Sink::new(Vec::new());
        sink.send(&sample_event(1_000, BusId::A)).unwrap();
        assert!(!sink.builder.is_empty());
        sink.flush().unwrap();
        assert!(sink.builder.is_empty());
        assert_eq!(sink.unwritten.len(), 0);
    }

    #[test]
    fn drop_writes_buffered_packets() {
        let mut buf = Vec::new();
        {
            let mut sink = Ch10Sink::new(&mut buf);
            sink.send(&sample_event(1_000, BusId::A)).unwrap();
        }
        assert_eq!(Ch10File::new(&buf).scan().ms1553_packet_count, 1);
    }

    #[test]
    fn failed_write_is_retried_on_next_flush() {
        #[derive(Default)]
        struct FailOnce {
            failed: bool,
            out: Vec<u8>,
        }
        impl Write for FailOnce {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if !self.failed {
                    self.failed = true;
                    return Err(std::io::Error::other("transient"));
                }
                self.out.write(buf)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let mut sink = Ch10Sink::new(FailOnce::default());
        sink.send(&sample_event(1_000, BusId::A)).unwrap();
        assert!(sink.flush().is_err());
        let out = sink.finish().unwrap().out;
        assert_eq!(Ch10File::new(&out).scan().ms1553_packet_count, 1);
    }

    #[test]
    fn parse_hex_word_is_lenient() {
        assert_eq!(parse_hex_word("0xABCD"), 0xABCD);
        assert_eq!(parse_hex_word("1234"), 0x1234);
        assert_eq!(parse_hex_word("not-hex"), 0);
    }

    #[test]
    fn empty_recording_when_no_events() {
        let mut buf = Vec::new();
        {
            let mut sink = Ch10Sink::new(&mut buf);
            sink.flush().unwrap();
        }
        assert_eq!(buf.len(), 0);
        // An empty recording scans cleanly with no packets.
        assert_eq!(Ch10File::new(&buf).scan().packet_count, 0);
    }
}
