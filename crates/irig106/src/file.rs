//! Chapter 10 file recording: whole-`.ch10` reading and writing (§10.6.2).
//!
//! A Chapter 10 recording is a sequence of Chapter 11 packets (§10.6.2). The
//! standard requires a setup record (TMATS) first and recurring time packets so
//! the free-running relative time counter (RTC) can be correlated to absolute
//! time (§10.6.2, §11.2.1.1i).
//!
//! [`Ch10File`] reads such a recording from a byte slice on top of the
//! foundation [`crate::PacketReader`], adding the recording-level concerns:
//!
//! - per-channel **sequence-number continuity** checks (§11.2.1.1f);
//! - **data-overflow** detection via the packet flags (§11.2.1.1g);
//! - **sync recovery** after a corrupt packet (delegated to the reader's
//!   resynchronization, §11.2.1.1a);
//! - a strict/lenient **checksum-verification policy** (§11.2.1.1j, §11.2.1.4);
//! - iterating every packet and exposing 1553 messages with **absolute time**
//!   derived from secondary-header times via [`crate::TimeCorrelation`]
//!   (§11.2.1.2).
//!
//! [`Ch10Writer`] is the inverse: it assembles a valid recording — TMATS first,
//! recurring time packets, monotonically increasing per-channel sequence
//! numbers, then 1553 packets — that [`Ch10File`] reads back.
//!
//! ## Body decoding boundary
//!
//! Time and TMATS *body* decoding is owned by the body module (and a sibling
//! agent). To stay independent of that decoder, absolute time is conveyed and
//! recovered through the IEEE-1588 secondary header (§11.2.1.2), which the
//! foundation already parses. When the time-packet body decoder lands, callers
//! may seed [`Ch10File::messages_1553_with`] from it instead.

use crate::body::data_type;
use crate::ms1553::{Ms1553Body, Ms1553Message, Ms1553Reader};
use crate::packet::ChecksumType;
use crate::reader::{PacketReader, ReaderOptions};
use crate::secondary::SecondaryTime;
use crate::time::{AbsoluteTime, TimeCorrelation};
use crate::writer::PacketWriter;

/// How rigorously [`Ch10File`] verifies packet checksums (§11.2.1.1j).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksumPolicy {
    /// Verify header, secondary-header, and data checksums; a mismatch stops
    /// iteration of that packet (the reader still resynchronizes).
    Strict,
    /// Skip checksum verification, keeping malformed-but-parseable traffic
    /// (the no-discard contract). Sync recovery still applies.
    Lenient,
}

impl ChecksumPolicy {
    /// Translate the policy into foundation [`ReaderOptions`]. Both policies
    /// enable sync recovery so a single corrupt packet never aborts the file.
    #[must_use]
    pub const fn reader_options(self) -> ReaderOptions {
        match self {
            ChecksumPolicy::Strict => ReaderOptions {
                verify_header_checksums: true,
                verify_data_checksum: true,
                recover_on_error: true,
            },
            ChecksumPolicy::Lenient => ReaderOptions {
                verify_header_checksums: false,
                verify_data_checksum: false,
                recover_on_error: true,
            },
        }
    }
}

/// A MIL-STD-1553 message with the absolute time it occurred, when a time
/// correlation is available (§11.2.1.2, §11.2.4.2c1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedMs1553Message {
    /// The channel the packet was recorded on (§11.2.1.1b).
    pub channel_id: u16,
    /// The intra-packet relative time counter value (§11.2.4.2c1).
    pub rtc: u64,
    /// Absolute time, if a [`TimeCorrelation`] was established for the file.
    pub absolute_time: Option<AbsoluteTime>,
    /// The framed 1553 message (verbatim words + status, §11.2.4.2).
    pub message: Ms1553Message,
}

/// A recording-level summary produced by [`Ch10File::scan`] (§10.6.2).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ch10Report {
    /// Total packets successfully parsed.
    pub packet_count: u32,
    /// Distinct channel IDs seen, with the count of packets on each, in
    /// first-seen order.
    pub channels: Vec<(u16, u32)>,
    /// TMATS (`0x01`) packet count (§10.6.2 requires one first).
    pub tmats_count: u32,
    /// `true` when the first packet is a TMATS setup record (§10.6.2).
    pub tmats_first: bool,
    /// Time-packet (`0x11`) count (§10.6.2 recurring time packets).
    pub time_packet_count: u32,
    /// 1553 (`0x19`) packet count.
    pub ms1553_packet_count: u32,
    /// Total 1553 messages framed across all 1553 packets.
    pub ms1553_message_count: u32,
    /// Per-channel sequence-continuity breaks (§11.2.1.1f): expected vs found.
    pub sequence_gaps: u32,
    /// Packets flagging a data overflow (§11.2.1.1g).
    pub data_overflows: u32,
    /// Smallest RTC observed across packet headers (§11.2.1.1i).
    pub min_rtc: Option<u64>,
    /// Largest RTC observed across packet headers.
    pub max_rtc: Option<u64>,
}

impl Ch10Report {
    /// RTC span (max − min) in ticks, when at least one packet was seen.
    #[must_use]
    pub fn rtc_span(&self) -> Option<u64> {
        match (self.min_rtc, self.max_rtc) {
            (Some(min), Some(max)) => Some(max.saturating_sub(min)),
            _ => None,
        }
    }

    fn record_channel(&mut self, channel_id: u16) {
        if let Some(entry) = self.channels.iter_mut().find(|(id, _)| *id == channel_id) {
            entry.1 += 1;
        } else {
            self.channels.push((channel_id, 1));
        }
    }
}

/// Reads a whole Chapter 10 recording from a byte slice (§10.6.2).
#[derive(Debug, Clone)]
pub struct Ch10File<'a> {
    bytes: &'a [u8],
    options: ReaderOptions,
}

impl<'a> Ch10File<'a> {
    /// Open a recording with the strict checksum policy (the safe default).
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        Self::with_policy(bytes, ChecksumPolicy::Strict)
    }

    /// Open a recording with an explicit checksum policy (§11.2.1.1j).
    #[must_use]
    pub fn with_policy(bytes: &'a [u8], policy: ChecksumPolicy) -> Self {
        Ch10File {
            bytes,
            options: policy.reader_options(),
        }
    }

    /// A fresh foundation reader over the recording bytes.
    fn reader(&self) -> PacketReader<'a> {
        PacketReader::with_options(self.bytes, self.options)
    }

    /// Iterate every successfully parsed packet, applying sync recovery on
    /// corruption (§11.2.1.1a). Errors are surfaced by the underlying reader
    /// and skipped; use [`Ch10File::scan`] for a structured summary.
    pub fn packets(&self) -> impl Iterator<Item = crate::RawPacket<'a>> {
        self.reader().filter_map(Result::ok)
    }

    /// Scan the whole recording and return a [`Ch10Report`]: packet/channel
    /// counts, TMATS/time-packet presence, per-channel sequence continuity
    /// (§11.2.1.1f), data overflows (§11.2.1.1g), and the RTC span.
    #[must_use]
    pub fn scan(&self) -> Ch10Report {
        let mut report = Ch10Report::default();
        // Expected next sequence number per channel (§11.2.1.1f).
        let mut next_seq: Vec<(u16, u8)> = Vec::new();
        let mut first = true;
        for packet in self.packets() {
            let header = packet.header();
            report.packet_count += 1;
            report.record_channel(header.channel_id);

            report.min_rtc = Some(report.min_rtc.map_or(header.rtc, |m| m.min(header.rtc)));
            report.max_rtc = Some(report.max_rtc.map_or(header.rtc, |m| m.max(header.rtc)));

            match header.data_type {
                data_type::COMPUTER_GENERATED_FORMAT_1_TMATS => {
                    report.tmats_count += 1;
                    if first {
                        report.tmats_first = true;
                    }
                }
                data_type::TIME_FORMAT_1 => report.time_packet_count += 1,
                data_type::MIL_STD_1553_FORMAT_1 => {
                    report.ms1553_packet_count += 1;
                    if let Ok(reader) = Ms1553Reader::new(packet.body()) {
                        let count = reader.filter_map(Result::ok).count();
                        report.ms1553_message_count = report
                            .ms1553_message_count
                            .saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
                    }
                }
                _ => {}
            }

            if header.flags.data_overflow() {
                report.data_overflows += 1;
            }

            // Sequence-continuity check (§11.2.1.1f): the per-channel sequence
            // number increments by one and wraps modulo 256.
            if let Some(entry) = next_seq.iter_mut().find(|(id, _)| *id == header.channel_id) {
                if entry.1 != header.sequence_number {
                    report.sequence_gaps += 1;
                }
                entry.1 = header.sequence_number.wrapping_add(1);
            } else {
                next_seq.push((header.channel_id, header.sequence_number.wrapping_add(1)));
            }

            first = false;
        }
        report
    }

    /// Establish an RTC→absolute time correlation from the first packet that
    /// carries an IEEE-1588 secondary-header time (§11.2.1.2). Returns `None`
    /// if no such packet exists.
    ///
    /// IEEE-1588 is used because it is an unambiguous absolute time; Chapter-4
    /// and ERTC secondary formats require the time-packet body decoder (owned
    /// by the body module) and are intentionally not interpreted here.
    #[must_use]
    pub fn time_correlation(&self) -> Option<TimeCorrelation> {
        for packet in self.packets() {
            if let Some(sec) = packet.secondary_header()
                && let SecondaryTime::Ieee1588 {
                    seconds,
                    nanoseconds,
                } = sec.time
            {
                let abs = i128::from(seconds) * 1_000_000_000 + i128::from(nanoseconds);
                return Some(TimeCorrelation::new(
                    packet.header().rtc,
                    AbsoluteTime::from_nanos(abs),
                ));
            }
        }
        None
    }

    /// All framed 1553 messages in the recording, time-tagged with absolute
    /// time using the file's own [`Ch10File::time_correlation`] when available
    /// (§11.2.4.2, §11.2.1.2).
    #[must_use]
    pub fn messages_1553(&self) -> Vec<TimedMs1553Message> {
        match self.time_correlation() {
            Some(corr) => self.messages_1553_with(Some(corr)),
            None => self.messages_1553_with(None),
        }
    }

    /// All framed 1553 messages, time-tagged using a caller-supplied
    /// correlation (e.g. seeded from a decoded time packet). When `correlation`
    /// is `None`, [`TimedMs1553Message::absolute_time`] is `None`.
    #[must_use]
    pub fn messages_1553_with(
        &self,
        correlation: Option<TimeCorrelation>,
    ) -> Vec<TimedMs1553Message> {
        let mut out = Vec::new();
        for packet in self.packets() {
            let header = packet.header();
            if header.data_type != data_type::MIL_STD_1553_FORMAT_1 {
                continue;
            }
            let Ok(reader) = Ms1553Reader::new(packet.body()) else {
                continue;
            };
            for message in reader.filter_map(Result::ok) {
                let absolute_time = correlation.map(|c| c.absolute_at(message.ipts));
                out.push(TimedMs1553Message {
                    channel_id: header.channel_id,
                    rtc: message.ipts,
                    absolute_time,
                    message,
                });
            }
        }
        out
    }
}

/// Assembles a valid Chapter 10 recording (§10.6.2): a TMATS setup record
/// first, recurring time packets, and 1553 data packets, all with
/// monotonically increasing per-channel sequence numbers (§11.2.1.1f).
///
/// Absolute time is conveyed through IEEE-1588 secondary headers (§11.2.1.2) so
/// [`Ch10File`] can correlate RTC to absolute time without the time-packet body
/// decoder.
#[derive(Debug, Clone)]
pub struct Ch10Writer {
    out: Vec<u8>,
    // Per-channel next sequence number (§11.2.1.1f).
    next_seq: Vec<(u16, u8)>,
    checksum: ChecksumType,
}

impl Default for Ch10Writer {
    fn default() -> Self {
        Self::new()
    }
}

impl Ch10Writer {
    /// Begin an empty recording. Packets default to a 16-bit data checksum
    /// trailer (§11.2.1.4).
    #[must_use]
    pub fn new() -> Self {
        Ch10Writer {
            out: Vec::new(),
            next_seq: Vec::new(),
            checksum: ChecksumType::Sixteen,
        }
    }

    /// Set the trailer data-checksum width applied to subsequent packets.
    #[must_use]
    pub fn with_checksum(mut self, checksum: ChecksumType) -> Self {
        self.checksum = checksum;
        self
    }

    /// The next sequence number for `channel_id`, advancing the per-channel
    /// counter (§11.2.1.1f).
    fn take_seq(&mut self, channel_id: u16) -> u8 {
        if let Some(entry) = self.next_seq.iter_mut().find(|(id, _)| *id == channel_id) {
            let seq = entry.1;
            entry.1 = seq.wrapping_add(1);
            seq
        } else {
            self.next_seq.push((channel_id, 1));
            0
        }
    }

    /// Split an absolute time into whole seconds and the nanoseconds within the
    /// second, saturating rather than wrapping on out-of-range input.
    fn split_seconds_nanos(absolute_time: AbsoluteTime) -> (u64, u32) {
        let nanos = absolute_time.nanos().max(0);
        let seconds = u64::try_from(nanos / 1_000_000_000).unwrap_or(u64::MAX);
        let nanoseconds = u32::try_from(nanos % 1_000_000_000).unwrap_or(0);
        (seconds, nanoseconds)
    }

    fn absolute_secondary(absolute_time: AbsoluteTime) -> SecondaryTime {
        let (seconds, nanoseconds) = Self::split_seconds_nanos(absolute_time);
        SecondaryTime::Ieee1588 {
            // Seconds is a 32-bit field in the IEEE-1588 secondary header
            // (§11.2.1.2, Figure 11-5).
            seconds: u32::try_from(seconds).unwrap_or(u32::MAX),
            nanoseconds,
        }
    }

    /// Append a TMATS (Computer-Generated Data, Format 1) setup record carrying
    /// `setup` as its ASCII body (§10.6.2, §11.2.4 data type `0x01`).
    ///
    /// The body is a zero CSDW followed by the setup text; semantic TMATS
    /// attribute content is the caller's responsibility.
    pub fn push_tmats(&mut self, channel_id: u16, rtc: u64, setup: &str) {
        let mut body = Vec::with_capacity(4 + setup.len());
        body.extend_from_slice(&0u32.to_le_bytes()); // channel-specific data word
        body.extend_from_slice(setup.as_bytes());
        let seq = self.take_seq(channel_id);
        let writer = PacketWriter::new(
            channel_id,
            data_type::COMPUTER_GENERATED_FORMAT_1_TMATS,
            rtc,
            body,
        )
        .with_sequence_number(seq)
        .with_checksum(self.checksum);
        writer.write_to(&mut self.out);
    }

    /// Append a time packet (Time Data, Format 1, `0x11`) establishing the
    /// RTC→absolute correlation through an IEEE-1588 secondary header
    /// (§10.6.2, §11.2.1.2).
    ///
    /// The body is the UTC date and time in the BCD "day, month, and year"
    /// layout (§11.2.3.2, Figure 11-14), at 10 ms resolution, with the
    /// real-time-clock format and internal time source.
    pub fn push_time_packet(&mut self, channel_id: u16, rtc: u64, absolute_time: AbsoluteTime) {
        let (seconds, nanoseconds) = Self::split_seconds_nanos(absolute_time);
        let body = time_format_1_body(seconds, nanoseconds);
        let seq = self.take_seq(channel_id);
        let writer = PacketWriter::new(channel_id, data_type::TIME_FORMAT_1, rtc, body)
            .with_sequence_number(seq)
            .with_secondary_time(Self::absolute_secondary(absolute_time))
            .with_checksum(self.checksum);
        writer.write_to(&mut self.out);
    }

    /// Append a MIL-STD-1553 Format 1 data packet (`0x19`) carrying `messages`
    /// (§11.2.4.2). When `absolute_time` is provided, an IEEE-1588 secondary
    /// header is attached so the messages can be correlated to absolute time
    /// (§11.2.1.2).
    pub fn push_ms1553_packet(
        &mut self,
        channel_id: u16,
        rtc: u64,
        messages: &[Ms1553Message],
        absolute_time: Option<AbsoluteTime>,
    ) {
        let mut body = Ms1553Body::new();
        for msg in messages {
            body = body.push(msg.clone());
        }
        let seq = self.take_seq(channel_id);
        let mut writer = PacketWriter::new(
            channel_id,
            data_type::MIL_STD_1553_FORMAT_1,
            rtc,
            body.to_body(),
        )
        .with_sequence_number(seq)
        .with_checksum(self.checksum);
        if let Some(abs) = absolute_time {
            writer = writer
                .with_secondary_time(Self::absolute_secondary(abs))
                .with_ipts_from_secondary(false);
        }
        writer.write_to(&mut self.out);
    }

    /// Remove and return the bytes assembled so far. Per-channel sequence
    /// numbers carry over to subsequent packets.
    pub fn drain_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }

    /// Whether nothing is currently buffered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.out.is_empty()
    }

    /// Total serialized length so far in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.out.len()
    }

    /// Finish and return the recording bytes.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.out
    }

    /// Borrow the recording bytes assembled so far.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.out
    }
}

/// Gregorian `(year, month, day)` for a day count since 1970-01-01
/// (Howard Hinnant's `civil_from_days`, restricted to non-negative days).
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

/// Pack decimal digits, least significant first, into 4-bit BCD nibbles.
fn bcd(value: u64) -> u16 {
    (0..4u32).fold(0, |word, i| {
        let digit = u16::try_from(value / 10u64.pow(i) % 10).unwrap_or(0);
        word | (digit << (4 * i))
    })
}

/// Time Data Format 1 body: CSDW plus four BCD words (§11.2.3.2, Figure 11-14).
fn time_format_1_body(seconds: u64, nanoseconds: u32) -> Vec<u8> {
    const DATE_DAY_MONTH_YEAR: u32 = 1 << 9;
    const LEAP_YEAR: u32 = 1 << 8;
    const FORMAT_REAL_TIME_CLOCK: u32 = 0x3 << 4;

    let (year, month, day) = civil_from_days(seconds / 86_400);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let csdw = DATE_DAY_MONTH_YEAR | FORMAT_REAL_TIME_CLOCK | if leap { LEAP_YEAR } else { 0 };

    let of_day = seconds % 86_400;
    let centiseconds = u64::from(nanoseconds / 10_000_000);
    let words = [
        bcd(centiseconds) | (bcd(of_day % 60) << 8),
        bcd(of_day / 60 % 60) | (bcd(of_day / 3600) << 8),
        bcd(day) | (bcd(month) << 8),
        bcd(year),
    ];

    let mut body = Vec::with_capacity(12);
    body.extend_from_slice(&csdw.to_le_bytes());
    for word in words {
        body.extend_from_slice(&word.to_le_bytes());
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::time_pkt::{TimeBody, TimeFormat, TimeOfYear, TimeSource};
    use crate::ms1553::BlockStatusWord;
    use crate::packet::HEADER_LEN;

    fn msg(ipts: u64, bus_b: bool, words: Vec<u16>) -> Ms1553Message {
        Ms1553Message {
            ipts,
            block_status: BlockStatusWord::build(bus_b, false, false),
            gap_times: 0,
            words,
        }
    }

    /// Build a small but representative recording.
    fn sample_recording() -> Vec<u8> {
        let mut w = Ch10Writer::new();
        let epoch = AbsoluteTime::from_nanos(1_700_000_000_000_000_000);
        w.push_tmats(0x0000, 0, "G\\DSI\\N:1;\r\n");
        w.push_time_packet(0x0001, 100, epoch);
        w.push_ms1553_packet(
            0x0010,
            1_000,
            &[
                msg(1_000, false, vec![0x1842, 0x1111, 0x2800]),
                msg(1_200, true, vec![0x0C22, 0x2800, 0x4242]),
            ],
            Some(epoch),
        );
        w.push_ms1553_packet(
            0x0010,
            2_000,
            &[msg(2_000, false, vec![0x1842, 0x9999, 0x2800])],
            Some(epoch),
        );
        w.into_bytes()
    }

    fn time_body_for(nanos: i128) -> TimeBody {
        let mut w = Ch10Writer::new();
        w.push_time_packet(1, 0, AbsoluteTime::from_nanos(nanos));
        let bytes = w.into_bytes();
        let packet = Ch10File::new(&bytes).packets().next().unwrap();
        TimeBody::parse(packet.body()).unwrap()
    }

    #[test]
    fn time_packet_body_is_bcd_day_month_year() {
        let body = time_body_for(1_700_000_000_450_000_000);
        assert_eq!(body.format, TimeFormat::RealTimeClock);
        assert_eq!(body.source, TimeSource::Internal);
        assert!(!body.leap_year);
        assert_eq!(
            body.time,
            TimeOfYear::DayMonthYear {
                day: 14,
                month: 11,
                year: 2023,
                hours: 22,
                minutes: 13,
                seconds: 20,
                milliseconds: 450,
            }
        );
    }

    #[test]
    fn time_packet_body_handles_leap_day() {
        // 2024-02-29 23:59:59.990 UTC.
        let body = time_body_for(1_709_251_199_990_000_000);
        assert!(body.leap_year);
        assert_eq!(
            body.time,
            TimeOfYear::DayMonthYear {
                day: 29,
                month: 2,
                year: 2024,
                hours: 23,
                minutes: 59,
                seconds: 59,
                milliseconds: 990,
            }
        );
    }

    #[test]
    fn drain_bytes_keeps_sequence_numbers() {
        let mut w = Ch10Writer::new();
        w.push_tmats(1, 0, "a");
        let mut bytes = w.drain_bytes();
        assert!(w.is_empty());
        w.push_tmats(1, 0, "b");
        bytes.extend(w.drain_bytes());
        let report = Ch10File::new(&bytes).scan();
        assert_eq!(report.packet_count, 2);
        assert_eq!(report.sequence_gaps, 0);
    }

    #[test]
    fn writer_recording_reads_back() {
        let bytes = sample_recording();
        let file = Ch10File::new(&bytes);
        let report = file.scan();
        assert_eq!(report.packet_count, 4);
        assert!(report.tmats_first);
        assert_eq!(report.tmats_count, 1);
        assert_eq!(report.time_packet_count, 1);
        assert_eq!(report.ms1553_packet_count, 2);
        assert_eq!(report.ms1553_message_count, 3);
        // No continuity breaks: channel 0x0010 carries seq 0 then 1.
        assert_eq!(report.sequence_gaps, 0);
        assert_eq!(report.data_overflows, 0);
    }

    #[test]
    fn messages_carry_absolute_time() {
        let bytes = sample_recording();
        let file = Ch10File::new(&bytes);
        let messages = file.messages_1553();
        assert_eq!(messages.len(), 3);
        // Correlation exists (IEEE-1588 secondary header), so all messages have
        // an absolute time.
        assert!(messages.iter().all(|m| m.absolute_time.is_some()));
        // First message RTC == its IPTS.
        assert_eq!(messages[0].rtc, 1_000);
        let corr = file.time_correlation().expect("correlation");
        assert_eq!(
            messages[0].absolute_time.unwrap().nanos(),
            corr.absolute_at(1_000).nanos()
        );
    }

    #[test]
    fn strict_policy_recovers_after_corrupt_packet() {
        let mut bytes = sample_recording();
        // Corrupt a byte inside the first packet's body; the reader should
        // resynchronize to the next 0xEB25 sync and keep going.
        bytes[HEADER_LEN + 2] ^= 0xFF;
        let file = Ch10File::with_policy(&bytes, ChecksumPolicy::Strict);
        let report = file.scan();
        // At least the later packets are still recovered.
        assert!(
            report.packet_count >= 3,
            "recovered {} packets",
            report.packet_count
        );
    }

    #[test]
    fn lenient_policy_keeps_checksum_mismatches() {
        let mut bytes = sample_recording();
        // Flip a body byte in the last 1553 packet without fixing the data
        // checksum. Lenient skips verification and still frames the packet.
        let last = bytes.len() - 6;
        bytes[last] ^= 0x01;
        let lenient = Ch10File::with_policy(&bytes, ChecksumPolicy::Lenient).scan();
        assert_eq!(lenient.packet_count, 4);
    }

    #[test]
    fn sequence_gap_is_detected() {
        let mut w = Ch10Writer::new();
        w.push_ms1553_packet(0x0010, 1, &[msg(1, false, vec![0x1842, 0, 0x2800])], None);
        // Hand-craft a second packet on the same channel with a wrong sequence
        // number by writing directly.
        let pw = PacketWriter::new(0x0010, data_type::MIL_STD_1553_FORMAT_1, 2, {
            Ms1553Body::new()
                .push(msg(2, false, vec![0x1842, 0, 0x2800]))
                .to_body()
        })
        .with_sequence_number(5) // expected 1, jump to 5
        .with_checksum(ChecksumType::Sixteen);
        let mut bytes = w.into_bytes();
        pw.write_to(&mut bytes);
        let report = Ch10File::new(&bytes).scan();
        assert_eq!(report.sequence_gaps, 1);
    }

    #[test]
    fn data_overflow_flag_is_counted() {
        let body = Ms1553Body::new()
            .push(msg(1, false, vec![0x1842, 0, 0x2800]))
            .to_body();
        let pw = PacketWriter::new(0x0010, data_type::MIL_STD_1553_FORMAT_1, 1, body)
            .with_data_overflow(true)
            .with_checksum(ChecksumType::Sixteen);
        let bytes = pw.to_vec();
        let report = Ch10File::new(&bytes).scan();
        assert_eq!(report.data_overflows, 1);
    }

    #[test]
    fn empty_file_scans_cleanly() {
        let report = Ch10File::new(&[]).scan();
        assert_eq!(report.packet_count, 0);
        assert_eq!(report.rtc_span(), None);
    }
}
