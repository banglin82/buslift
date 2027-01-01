//! IRIG-106 Chapter 10 replay adapter (feature `ch10`).
//!
//! [`Ch10ReplayAdapter`] reads a whole `.ch10` recording with
//! [`irig106::Ch10File`] and replays the framed MIL-STD-1553 messages
//! (§11.2.4.2) into the passive [`BusCapture`] pipeline as a stream of
//! [`TimestampedWord`]s, so the existing bus monitor can reconstruct and
//! validate them exactly as if they had been captured live.
//!
//! A recorded 1553 message stores the words in wire order (§11.2.4.2) but not
//! their individual sync waveforms or sub-message timing. This adapter:
//!
//! - assigns each word a sync type (§4.3.3.5.1.1 command/status vs §4.3.3.5.2.1
//!   data) by decoding the leading command word to recover the transfer's
//!   structure;
//! - synthesizes intra-message word timing at the nominal 20 µs word time
//!   (§4.3.3.7) starting from the message's intra-packet time stamp, correlated
//!   to absolute time when the recording carries it (§11.2.1.2).
//!
//! Synthesized word timing is sufficient for message reconstruction; it is not
//! a faithful reproduction of on-bus response-time gaps (§4.3.3.8), so
//! response-time validation findings from replayed traffic are advisory.

use std::collections::VecDeque;

use irig106::body::data_type;
use irig106::ms1553::Ms1553Reader;
use irig106::{
    AbsoluteTime, Ch10File, ChecksumPolicy, PacketReader, ReaderOptions, SecondaryTime,
    TimeCorrelation, TimedMs1553Message,
};
use milstd1553_codec::decode_command;
use milstd1553_core::{BusId, RawWord, SyncType, Timestamp, TimestampedWord, TransmitReceive};

use crate::adapter::{AdapterCapabilities, BusAdapter, BusCapture};
use crate::error::AdapterError;

/// Nominal MIL-STD-1553 word time: 20 bit-times at 1 Mbit/s (§4.3.3.7).
const WORD_DURATION_NS: u64 = 20_000;

/// Replays the 1553 messages of a `.ch10` recording as timestamped words.
#[derive(Debug, Default)]
pub struct Ch10ReplayAdapter {
    name: String,
    words: VecDeque<TimestampedWord>,
    open: bool,
}

impl Ch10ReplayAdapter {
    /// Build a replay adapter from in-memory `.ch10` recording bytes, using the
    /// strict checksum policy (§11.2.1.1j).
    ///
    /// # Errors
    /// Never fails on malformed packets (they are skipped with sync recovery,
    /// §11.2.1.1a); returns [`AdapterError`] only for future fallible setup.
    pub fn from_bytes(name: impl Into<String>, bytes: &[u8]) -> Result<Self, AdapterError> {
        Self::from_bytes_with(name, bytes, ChecksumPolicy::Strict)
    }

    /// Build a replay adapter with an explicit checksum policy.
    ///
    /// # Errors
    /// See [`Ch10ReplayAdapter::from_bytes`].
    pub fn from_bytes_with(
        name: impl Into<String>,
        bytes: &[u8],
        policy: ChecksumPolicy,
    ) -> Result<Self, AdapterError> {
        let file = Ch10File::with_policy(bytes, policy);
        let mut words = VecDeque::new();
        for timed in file.messages_1553() {
            flatten_message(&timed, &mut words);
        }
        Ok(Self {
            name: name.into(),
            words,
            open: false,
        })
    }

    /// Read a `.ch10` recording from disk and build a replay adapter.
    ///
    /// # Errors
    /// Returns [`AdapterError::Io`] if the file cannot be read.
    pub fn from_path(
        name: impl Into<String>,
        path: impl AsRef<std::path::Path>,
    ) -> Result<Self, AdapterError> {
        let bytes = std::fs::read(path).map_err(|e| AdapterError::Io(e.to_string()))?;
        Self::from_bytes(name, &bytes)
    }

    /// Number of timestamped words queued for replay.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.words.len()
    }
}

/// Stateful, per-aircraft decoder for individually delivered Chapter 11
/// packets (e.g. reassembled from live UDP datagrams).
///
/// Unlike [`Ch10ReplayAdapter`], which sees a whole recording, this keeps the
/// RTC-to-absolute-time correlation learned from IEEE-1588 secondary headers
/// across calls, so each aircraft stream needs its own decoder.
#[derive(Debug, Clone)]
pub struct Ch10PacketDecoder {
    correlation: Option<TimeCorrelation>,
    options: ReaderOptions,
}

impl Default for Ch10PacketDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Ch10PacketDecoder {
    /// A decoder with the strict checksum policy (§11.2.1.1j).
    #[must_use]
    pub fn new() -> Self {
        Self::with_policy(ChecksumPolicy::Strict)
    }

    /// A decoder with an explicit checksum policy.
    #[must_use]
    pub fn with_policy(policy: ChecksumPolicy) -> Self {
        Self {
            correlation: None,
            options: policy.reader_options(),
        }
    }

    /// The time correlation learned so far, if any.
    #[must_use]
    pub fn time_correlation(&self) -> Option<TimeCorrelation> {
        self.correlation
    }

    /// Decode one Chapter 11 packet. Updates the time correlation from an
    /// IEEE-1588 secondary header (§11.2.1.2) and, for 1553 packets, returns
    /// the contained messages flattened into timestamped words. Malformed or
    /// non-1553 packets yield no words.
    pub fn decode_packet(&mut self, packet_bytes: &[u8]) -> Vec<TimestampedWord> {
        let Some(Ok(packet)) = PacketReader::with_options(packet_bytes, self.options).next() else {
            return Vec::new();
        };
        let header = packet.header();
        if let Some(sec) = packet.secondary_header()
            && let SecondaryTime::Ieee1588 {
                seconds,
                nanoseconds,
            } = sec.time
        {
            let abs = i128::from(seconds) * 1_000_000_000 + i128::from(nanoseconds);
            self.correlation = Some(TimeCorrelation::new(
                header.rtc,
                AbsoluteTime::from_nanos(abs),
            ));
        }
        let mut words = VecDeque::new();
        if header.data_type == data_type::MIL_STD_1553_FORMAT_1
            && let Ok(reader) = Ms1553Reader::new(packet.body())
        {
            for message in reader.filter_map(Result::ok) {
                let timed = TimedMs1553Message {
                    channel_id: header.channel_id,
                    rtc: message.ipts,
                    absolute_time: self.correlation.map(|c| c.absolute_at(message.ipts)),
                    message,
                };
                flatten_message(&timed, &mut words);
            }
        }
        words.into()
    }
}

/// Flatten one timed 1553 message into timestamped words with sync types and
/// nominal word timing.
fn flatten_message(timed: &TimedMs1553Message, out: &mut VecDeque<TimestampedWord>) {
    let words = &timed.message.words;
    if words.is_empty() {
        return;
    }
    let bus = if timed.message.block_status.bus_is_b() {
        BusId::B
    } else {
        BusId::A
    };
    // Anchor word timing on absolute time when available, else the relative
    // time counter scaled to nanoseconds (§11.2.1.1i, 100 ns/tick).
    let start_ns: u64 = match timed.absolute_time {
        Some(a) => u64::try_from(a.nanos().max(0)).unwrap_or(u64::MAX),
        None => timed.rtc.saturating_mul(irig106::RTC_TICK_NANOS),
    };

    let syncs = classify_syncs(words, timed.message.block_status.rt_to_rt());
    for (i, (&value, &sync)) in words.iter().zip(syncs.iter()).enumerate() {
        let offset = (i as u64).saturating_mul(WORD_DURATION_NS);
        out.push_back(TimestampedWord {
            // Parity is not recorded per word; emit valid (odd) parity so the
            // word is well-formed for the monitor (§4.3.3.5.1.6).
            word: RawWord::new(sync, value, odd_parity(value)),
            timestamp: Timestamp::from_nanos(start_ns.saturating_add(offset)),
            bus,
        });
    }
}

/// Assign sync waveforms to a message's words from its wire layout
/// (§4.3.3.6). The first word is always a command word; data words use the
/// data sync, command/status words the command/status sync.
fn classify_syncs(words: &[u16], rt_to_rt: bool) -> Vec<SyncType> {
    let n = words.len();
    let mut syncs = vec![SyncType::Data; n];
    if n == 0 {
        return syncs;
    }
    syncs[0] = SyncType::CommandStatus;

    if rt_to_rt {
        // RT-to-RT (§4.3.3.6.3): recv command, xmit command, xmit status,
        // data(1..N), recv status. The receive status is suppressed for the
        // broadcast variant.
        if n >= 2 {
            syncs[1] = SyncType::CommandStatus;
        }
        if n >= 3 {
            syncs[2] = SyncType::CommandStatus;
        }
        let broadcast =
            decode_command(words[0]).is_ok_and(milstd1553_core::CommandWord::is_broadcast);
        if n >= 4 && !broadcast {
            syncs[n - 1] = SyncType::CommandStatus;
        }
        return syncs;
    }

    let command = decode_command(words[0]).ok();
    let is_transmit = command.is_some_and(|c| c.tr == TransmitReceive::Transmit);
    if is_transmit {
        // RT-to-BC / transmit mode (§4.3.3.6.2): command, status, data(1..N).
        if n >= 2 {
            syncs[1] = SyncType::CommandStatus;
        }
        // Remaining words are data (already defaulted).
    } else {
        // BC-to-RT / receive (§4.3.3.6.1): command, data(1..N), status.
        let data_count = data_word_count(words[0]);
        for (i, sync) in syncs.iter_mut().enumerate().skip(1) {
            *sync = if i <= data_count {
                SyncType::Data
            } else {
                SyncType::CommandStatus
            };
        }
    }
    syncs
}

/// Number of data words a receive command implies: the command word count, or
/// one for a mode command that carries a data word (§4.3.3.5.1.5, §4.3.3.5.1.7).
fn data_word_count(command_value: u16) -> usize {
    let Ok(command) = decode_command(command_value) else {
        return 0;
    };
    if let Some(count) = command.word_count() {
        return usize::from(count.get());
    }
    if let Some(mode) = command.mode_code()
        && mode.requires_data_word()
    {
        return 1;
    }
    0
}

/// Odd parity over the 16 information bits (§4.3.3.5.1.6).
fn odd_parity(value: u16) -> bool {
    value.count_ones().is_multiple_of(2)
}

impl BusAdapter for Ch10ReplayAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities {
            name: self.name.clone(),
            buses: vec![BusId::A, BusId::B],
            passive_only: true,
            hardware_timestamps: false,
        }
    }

    fn open(&mut self) -> Result<(), AdapterError> {
        self.open = true;
        Ok(())
    }

    fn close(&mut self) -> Result<(), AdapterError> {
        self.open = false;
        Ok(())
    }
}

impl BusCapture for Ch10ReplayAdapter {
    fn next_word(&mut self) -> Result<Option<TimestampedWord>, AdapterError> {
        if !self.open {
            return Err(AdapterError::NotOpen);
        }
        match self.words.pop_front() {
            Some(w) => Ok(Some(w)),
            None => Err(AdapterError::Exhausted),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use irig106::ms1553::{BlockStatusWord, Ms1553Message};
    use irig106::{AbsoluteTime, Ch10Writer};
    use milstd1553_bm::{BmEvent, BusMonitor};
    use milstd1553_codec::{encode_command, encode_data, encode_status};
    use milstd1553_core::{
        CommandWord, DataWord, MessageType, RemoteTerminalAddress, StatusWord, Subaddress,
    };

    fn bc_to_rt_words(rt: u8, sa: u8, data: &[u16]) -> Vec<u16> {
        let command = CommandWord::new(
            RemoteTerminalAddress::new(rt).unwrap(),
            TransmitReceive::Receive,
            Subaddress::new(sa).unwrap(),
            u8::try_from(data.len()).unwrap(),
        )
        .unwrap();
        let status = StatusWord::nominal(RemoteTerminalAddress::new(rt).unwrap());
        let mut words = vec![encode_command(&command)];
        words.extend(data.iter().map(|&d| encode_data(DataWord::new(d))));
        words.push(encode_status(&status));
        words
    }

    fn recording_with(messages: Vec<(Vec<u16>, bool)>) -> Vec<u8> {
        let mut writer = Ch10Writer::new();
        let channel = 0x0220;
        writer.push_tmats(channel, 0, "G\\106:11;\r\n");
        writer.push_time_packet(channel, 0, AbsoluteTime::from_nanos(0));
        for (rtc, (words, bus_b)) in messages.into_iter().enumerate() {
            let rtc = u64::try_from(rtc).unwrap();
            let msg = Ms1553Message {
                ipts: rtc,
                block_status: BlockStatusWord::build(bus_b, false, false),
                gap_times: 0,
                words,
            };
            writer.push_ms1553_packet(
                channel,
                rtc,
                std::slice::from_ref(&msg),
                Some(AbsoluteTime::from_nanos(i128::from(rtc) * 1_000_000)),
            );
        }
        writer.into_bytes()
    }

    #[test]
    fn flattens_messages_into_words_with_sync_types() {
        let bytes = recording_with(vec![(bc_to_rt_words(5, 1, &[0x1111, 0x2222]), false)]);
        let mut adapter = Ch10ReplayAdapter::from_bytes("ch10", &bytes).unwrap();
        adapter.open().unwrap();

        // command + 2 data + status = 4 words.
        let mut words = Vec::new();
        loop {
            match adapter.next_word() {
                Ok(Some(w)) => words.push(w),
                Err(AdapterError::Exhausted) => break,
                other => panic!("unexpected: {other:?}"),
            }
        }
        assert_eq!(words.len(), 4);
        assert_eq!(words[0].word.sync, SyncType::CommandStatus); // command
        assert_eq!(words[1].word.sync, SyncType::Data);
        assert_eq!(words[2].word.sync, SyncType::Data);
        assert_eq!(words[3].word.sync, SyncType::CommandStatus); // status
        assert_eq!(words[0].bus, BusId::A);
        // Words are spaced by the nominal word time.
        assert_eq!(
            words[1].timestamp.since(words[0].timestamp),
            WORD_DURATION_NS
        );
    }

    #[test]
    fn next_word_requires_open() {
        let bytes = recording_with(vec![(bc_to_rt_words(3, 2, &[0x00FF]), false)]);
        let mut adapter = Ch10ReplayAdapter::from_bytes("ch10", &bytes).unwrap();
        assert!(matches!(adapter.next_word(), Err(AdapterError::NotOpen)));
    }

    #[test]
    fn reconstructs_bc_to_rt_message_through_bus_monitor() {
        let bytes = recording_with(vec![
            (bc_to_rt_words(5, 1, &[0x1111, 0x2222]), false),
            (bc_to_rt_words(7, 3, &[0xABCD]), true),
        ]);
        let mut adapter = Ch10ReplayAdapter::from_bytes("ch10", &bytes).unwrap();
        adapter.open().unwrap();

        let mut bm = BusMonitor::new();
        let mut observed = Vec::new();
        loop {
            match adapter.next_word() {
                Ok(Some(w)) => {
                    for ev in bm.push(w) {
                        if let BmEvent::MessageObserved { message, .. } = ev {
                            observed.push(message);
                        }
                    }
                }
                Err(AdapterError::Exhausted) => break,
                other => panic!("unexpected: {other:?}"),
            }
        }

        assert_eq!(observed.len(), 2);
        assert_eq!(observed[0].message.message_type, MessageType::BcToRt);
        assert_eq!(observed[0].message.command.rt_address.value(), 5);
        assert_eq!(
            observed[0]
                .message
                .data
                .iter()
                .map(|d| d.value())
                .collect::<Vec<_>>(),
            vec![0x1111, 0x2222]
        );
        assert_eq!(observed[0].bus, BusId::A);
        assert_eq!(observed[1].message.command.rt_address.value(), 7);
        assert_eq!(observed[1].bus, BusId::B);
    }

    #[test]
    fn rt_to_rt_trailing_status_only_when_not_broadcast() {
        let command = |rt, tr| {
            encode_command(
                &CommandWord::new(
                    RemoteTerminalAddress::new(rt).unwrap(),
                    tr,
                    Subaddress::new(2).unwrap(),
                    2,
                )
                .unwrap(),
            )
        };
        let transmit = command(9, TransmitReceive::Transmit);
        // The broadcast variant has no receive status, so it is a word shorter.
        for (receiver, len, last) in [(31, 5, SyncType::Data), (7, 6, SyncType::CommandStatus)] {
            let words = [
                command(receiver, TransmitReceive::Receive),
                transmit,
                0x4800,
                0x1111,
                0x2222,
                0x3800,
            ];
            let syncs = classify_syncs(&words[..len], true);
            assert_eq!(syncs[..3], [SyncType::CommandStatus; 3]);
            assert_eq!(syncs[3], SyncType::Data);
            assert_eq!(syncs[len - 1], last, "receiver {receiver}");
        }
    }

    #[test]
    fn classifies_rt_to_bc_transmit_layout() {
        // command, status, data, data
        let command = CommandWord::new(
            RemoteTerminalAddress::new(9).unwrap(),
            TransmitReceive::Transmit,
            Subaddress::new(4).unwrap(),
            2,
        )
        .unwrap();
        let words = vec![encode_command(&command), 0x2800, 0x1234, 0x5678];
        let syncs = classify_syncs(&words, false);
        assert_eq!(
            syncs,
            vec![
                SyncType::CommandStatus,
                SyncType::CommandStatus,
                SyncType::Data,
                SyncType::Data
            ]
        );
    }

    #[test]
    fn packet_decoder_decodes_packets_fed_one_at_a_time() {
        let bytes = recording_with(vec![
            (bc_to_rt_words(5, 1, &[0x1111, 0x2222]), false),
            (bc_to_rt_words(7, 3, &[0xABCD]), true),
        ]);
        // Split the recording into its packets on the header length field.
        let mut packets = Vec::new();
        let mut rest = bytes.as_slice();
        while rest.len() >= 8 {
            let len = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
            packets.push(&rest[..len]);
            rest = &rest[len..];
        }
        assert_eq!(packets.len(), 4, "tmats + time + 2 x 1553");

        let mut decoder = Ch10PacketDecoder::new();
        assert_eq!(decoder.decode_packet(packets[0]).len(), 0);
        assert_eq!(decoder.decode_packet(packets[1]).len(), 0);
        let first = decoder.decode_packet(packets[2]);
        assert!(decoder.time_correlation().is_some());
        let second = decoder.decode_packet(packets[3]);
        assert_eq!((first.len(), second.len()), (4, 3));
        // Absolute time: the second message sits 1 ms after the first.
        assert_eq!(second[0].timestamp.since(first[0].timestamp), 1_000_000);

        let mut bm = BusMonitor::new();
        let mut events: Vec<_> = first
            .into_iter()
            .chain(second)
            .flat_map(|w| bm.push(w))
            .collect();
        events.extend(bm.flush());
        let observed: Vec<_> = events
            .into_iter()
            .filter_map(|ev| match ev {
                BmEvent::MessageObserved { message, .. } => Some(message),
                _ => None,
            })
            .collect();
        assert_eq!(observed.len(), 2);
        assert_eq!(observed[0].message.command.rt_address.value(), 5);
        assert_eq!(observed[1].message.command.rt_address.value(), 7);
        assert_eq!(observed[1].bus, BusId::B);
    }

    #[test]
    fn packet_decoder_ignores_garbage() {
        let mut decoder = Ch10PacketDecoder::default();
        assert_eq!(decoder.decode_packet(&[1, 2, 3]).len(), 0);
    }
}
