//! Deterministic fixtures: build well-formed (and deliberately malformed)
//! word sequences for tests and the CLI `generate-fixtures` command.
//!
//! Timestamps advance by one word-time (20 µs at 1 Mbit/s) plus a nominal
//! 6 µs response/gap spacing, so reconstructed timing falls inside the
//! standard's windows (§4.3.3.7–§4.3.3.8) by default.

use milstd1553_codec::{raw_from_command, raw_from_data, raw_from_status};
use milstd1553_core::{
    BusId, CommandWord, DataWord, RemoteTerminalAddress, StatusWord, Subaddress, Timestamp,
    TimestampedWord, TransmitReceive,
};

/// One word-time in nanoseconds (20 bit-times @ 1 Mbit/s).
pub const WORD_NS: u64 = 20_000;
/// Nominal inter-word spacing used by fixtures (response time / gap), 6 µs.
pub const SPACING_NS: u64 = 6_000;

/// Helper that lays words out at increasing, standard-compliant timestamps.
#[derive(Debug)]
struct Clock {
    now: u64,
    bus: BusId,
}

impl Clock {
    fn new(bus: BusId) -> Self {
        Self { now: 0, bus }
    }

    fn emit(&mut self, word: milstd1553_core::RawWord) -> TimestampedWord {
        let tw = TimestampedWord::new(word, Timestamp::from_nanos(self.now), self.bus);
        self.now += WORD_NS + SPACING_NS;
        tw
    }
}

fn rt(addr: u8) -> RemoteTerminalAddress {
    RemoteTerminalAddress::new(addr).expect("fixture RT address in range")
}

fn sa(addr: u8) -> Subaddress {
    Subaddress::new(addr).expect("fixture subaddress in range")
}

/// A valid BC-to-RT transfer: receive command + data words + status
/// (§4.3.3.6.1).
///
/// # Panics
/// Panics if `rt_addr` or `subaddr` exceed 31 (the 5-bit field maximum,
/// §4.3.3.5.1.2/.4). Callers taking untrusted input must validate first; the
/// `buslift generate-fixtures` CLI does this at its boundary.
#[must_use]
pub fn bc_to_rt(rt_addr: u8, subaddr: u8, data: &[u16], bus: BusId) -> Vec<TimestampedWord> {
    let count = u8::try_from(data.len().clamp(1, 32)).unwrap_or(1);
    // A word count of 32 is encoded as 0 (§4.3.3.5.1.5).
    let count_code = count % 32;
    let cmd = CommandWord::new(
        rt(rt_addr),
        TransmitReceive::Receive,
        sa(subaddr),
        count_code,
    )
    .expect("valid BC-to-RT command");
    let mut clock = Clock::new(bus);
    let mut words = vec![clock.emit(raw_from_command(&cmd))];
    for d in data {
        words.push(clock.emit(raw_from_data(DataWord::new(*d))));
    }
    words.push(clock.emit(raw_from_status(&StatusWord::nominal(rt(rt_addr)))));
    words
}

/// A valid RT-to-BC transfer: transmit command + status + data words
/// (§4.3.3.6.2).
///
/// # Panics
/// Panics if `rt_addr` or `subaddr` exceed 31 (§4.3.3.5.1.2/.4).
#[must_use]
pub fn rt_to_bc(rt_addr: u8, subaddr: u8, data: &[u16], bus: BusId) -> Vec<TimestampedWord> {
    let count = u8::try_from(data.len().clamp(1, 32)).unwrap_or(1);
    // A word count of 32 is encoded as 0 (§4.3.3.5.1.5).
    let count_code = count % 32;
    let cmd = CommandWord::new(
        rt(rt_addr),
        TransmitReceive::Transmit,
        sa(subaddr),
        count_code,
    )
    .expect("valid RT-to-BC command");
    let mut clock = Clock::new(bus);
    let mut words = vec![
        clock.emit(raw_from_command(&cmd)),
        clock.emit(raw_from_status(&StatusWord::nominal(rt(rt_addr)))),
    ];
    for d in data {
        words.push(clock.emit(raw_from_data(DataWord::new(*d))));
    }
    words
}

/// A valid mode command without a data word (§4.3.3.6.4).
///
/// # Panics
/// Panics if `rt_addr` or `mode_code` exceed 31 (§4.3.3.5.1.2/.6).
#[must_use]
pub fn mode_without_data(rt_addr: u8, mode_code: u8, bus: BusId) -> Vec<TimestampedWord> {
    let cmd = CommandWord::new(
        rt(rt_addr),
        TransmitReceive::Transmit,
        sa(0),
        mode_code & 0x1F,
    )
    .expect("valid mode command");
    let mut clock = Clock::new(bus);
    vec![
        clock.emit(raw_from_command(&cmd)),
        clock.emit(raw_from_status(&StatusWord::nominal(rt(rt_addr)))),
    ]
}

/// Corrupt the parity bit of a word, producing an intentionally invalid word
/// for negative tests (§4.4.1.1d).
#[must_use]
pub fn with_corrupt_parity(mut tw: TimestampedWord) -> TimestampedWord {
    tw.word.parity = !tw.word.parity;
    tw
}

#[cfg(test)]
mod tests {
    use super::*;
    use milstd1553_codec::decode_command;

    #[test]
    fn thirty_two_word_transfers_encode_count_as_zero() {
        let data = [0xAAAA; 32];
        for words in [
            bc_to_rt(3, 1, &data, BusId::A),
            rt_to_bc(3, 1, &data, BusId::A),
        ] {
            assert_eq!(words.len(), 34);
            let command = decode_command(words[0].word.value).unwrap();
            assert_eq!(command.word_count().unwrap().get(), 32);
        }
    }
}
