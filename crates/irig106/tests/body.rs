//! Golden-vector tests for the Chapter 11 per-data-type body parsers.
//!
//! Vectors are hand-built byte-for-byte against IRIG 106-23 Chapter 11:
//! MIL-STD-1553 Format 1 (§11.2.4.2, Figures 11-18/19/20/21), Time Data Format 1
//! (§11.2.3.2, Figures 11-12/13/14), and Computer-Generated Format 1 / TMATS
//! (§11.2.7.2, Figure 11-34). Each body is driven through the real
//! [`PacketReader`] so the framing and the body decode are exercised together.

use irig106::body::ms1553::Bus;
use irig106::body::time_pkt::{TimeFormat, TimeOfYear, TimeSource};
use irig106::{Irig106Error, PacketBody, PacketReader, SYNC_PATTERN, parse_body};

/// Independent 16-bit word sum (mod 2^16) over little-endian words, matching
/// the header checksum definition (§11.2.1.1j).
fn word_sum16(bytes: &[u8]) -> u16 {
    bytes.as_chunks::<2>().0.iter().fold(0u16, |acc, c| {
        acc.wrapping_add(u16::from_le_bytes([c[0], c[1]]))
    })
}

/// Build a complete, trailer-aligned packet (no data checksum) wrapping `body`
/// for the given `data_type`. The packet length is padded with filler to a
/// multiple of four (§11.2.1.4); `data_length` reports the unpadded body.
fn build_packet(data_type: u8, body: &[u8]) -> Vec<u8> {
    let data_length = u32::try_from(body.len()).unwrap();
    let mut region = body.to_vec();
    let filler = (4 - ((24 + region.len()) % 4)) % 4;
    region.resize(region.len() + filler, 0u8);
    let packet_length = u32::try_from(24 + region.len()).unwrap();

    let mut header = Vec::with_capacity(24);
    header.extend_from_slice(&SYNC_PATTERN.to_le_bytes()); // 0..2 sync
    header.extend_from_slice(&0u16.to_le_bytes()); // 2..4 channel id
    header.extend_from_slice(&packet_length.to_le_bytes()); // 4..8
    header.extend_from_slice(&data_length.to_le_bytes()); // 8..12
    header.push(0x01); // 12 version
    header.push(0x00); // 13 sequence
    header.push(0x00); // 14 flags: no secondary, checksum none
    header.push(data_type); // 15 data type
    header.extend_from_slice(&0u64.to_le_bytes()[..6]); // 16..22 RTC
    let checksum = word_sum16(&header);
    header.extend_from_slice(&checksum.to_le_bytes()); // 22..24

    let mut packet = header;
    packet.extend_from_slice(&region);
    packet
}

/// Parse the single packet wrapping `body` and return its decoded `PacketBody`.
fn parse_single(data_type: u8, body: &[u8]) -> Result<PacketBody, Irig106Error> {
    let packet = build_packet(data_type, body);
    let raw = PacketReader::new(&packet)
        .next()
        .expect("one packet")
        .expect("packet parses");
    parse_body(raw.header(), raw.body())
}

// ---------------------------------------------------------------------------
// MIL-STD-1553 Format 1 (0x19, §11.2.4.2)
// ---------------------------------------------------------------------------

/// Push one 1553 message (IPTS + IPDH + words) onto `body`.
fn push_1553_message(body: &mut Vec<u8>, ipts: u64, bsw: u16, gap: u16, words: &[u16]) {
    body.extend_from_slice(&ipts.to_le_bytes());
    body.extend_from_slice(&bsw.to_le_bytes());
    body.extend_from_slice(&gap.to_le_bytes());
    let length = u16::try_from(words.len() * 2).unwrap();
    body.extend_from_slice(&length.to_le_bytes());
    for w in words {
        body.extend_from_slice(&w.to_le_bytes());
    }
}

#[test]
fn ms1553_two_messages_decode_iph_bsw_and_words() {
    // §11.2.4.2a CSDW: TTB=10 (last bit of first word), MSGCOUNT=2.
    let csdw: u32 = (0b10 << 30) | 2;
    let mut body = csdw.to_le_bytes().to_vec();
    // Message 1: bus A, no errors; command + data + status (§11.2.4.2c).
    push_1553_message(
        &mut body,
        0x0000_0000_0000_1000,
        0x0000,
        0x0012,
        &[0x0C22, 0x1234, 0x0800],
    );
    // Message 2: bus B (BID bit13), RT-to-RT (RR bit11) => 0x2800.
    push_1553_message(
        &mut body,
        0x0000_0000_0000_2000,
        0x2800,
        0x140A,
        &[0x0822, 0x0C20, 0x0800, 0x1111, 0x2222, 0x0000],
    );

    let PacketBody::Ms1553(decoded) = parse_single(0x19, &body).unwrap() else {
        panic!("expected Ms1553 body");
    };
    assert_eq!(decoded.message_count, 2);
    assert_eq!(decoded.messages.len(), 2);

    let m1 = &decoded.messages[0];
    assert_eq!(m1.timestamp, 0x1000);
    assert_eq!(m1.block_status.bus(), Bus::A);
    assert!(!m1.block_status.rt_to_rt());
    assert!(!m1.block_status.any_error());
    assert_eq!(m1.gap_times.gap1_tenths_us(), 0x12);
    assert_eq!(m1.gap_times.gap2_tenths_us(), 0x00);
    assert_eq!(m1.length_bytes, 6);
    assert_eq!(m1.words, vec![0x0C22, 0x1234, 0x0800]);

    let m2 = &decoded.messages[1];
    assert_eq!(m2.timestamp, 0x2000);
    assert_eq!(m2.block_status.bus(), Bus::B);
    assert!(m2.block_status.rt_to_rt());
    assert_eq!(m2.gap_times.gap1_tenths_us(), 0x0A);
    assert_eq!(m2.gap_times.gap2_tenths_us(), 0x14);
    assert_eq!(m2.words.len(), 6);
}

#[test]
fn ms1553_block_status_word_error_flags_match_figure_11_20() {
    // Each error bit per Figure 11-20: ME=12, FE=10, TM=9, LE=5, SE=4, WE=3.
    let csdw: u32 = 1;
    let mut body = csdw.to_le_bytes().to_vec();
    let bsw = (1 << 12) | (1 << 10) | (1 << 9) | (1 << 5) | (1 << 4) | (1 << 3);
    push_1553_message(&mut body, 0, bsw, 0, &[0x0001]);

    let PacketBody::Ms1553(decoded) = parse_single(0x19, &body).unwrap() else {
        panic!("expected Ms1553 body");
    };
    let bsw = decoded.messages[0].block_status;
    assert!(bsw.message_error());
    assert!(bsw.format_error());
    assert!(bsw.response_timeout());
    assert!(bsw.word_count_error());
    assert!(bsw.sync_type_error());
    assert!(bsw.invalid_word_error());
    assert!(bsw.any_error());
    assert!(!bsw.rt_to_rt()); // bit 11 left clear
}

#[test]
fn ms1553_odd_length_word_is_rejected() {
    let csdw: u32 = 1;
    let mut body = csdw.to_le_bytes().to_vec();
    body.extend_from_slice(&0u64.to_le_bytes()); // IPTS
    body.extend_from_slice(&0u16.to_le_bytes()); // BSW
    body.extend_from_slice(&0u16.to_le_bytes()); // gap
    body.extend_from_slice(&3u16.to_le_bytes()); // odd length word
    body.extend_from_slice(&[0xAA, 0xBB, 0xCC]);

    let err = parse_single(0x19, &body).unwrap_err();
    assert!(matches!(err, Irig106Error::BadField { field, .. } if field.contains("length")));
}

#[test]
fn ms1553_truncated_message_words_do_not_panic() {
    let csdw: u32 = 1; // claims one message
    let mut body = csdw.to_le_bytes().to_vec();
    body.extend_from_slice(&0u64.to_le_bytes()); // IPTS
    body.extend_from_slice(&0u16.to_le_bytes()); // BSW
    body.extend_from_slice(&0u16.to_le_bytes()); // gap
    body.extend_from_slice(&8u16.to_le_bytes()); // length says 8 bytes
    body.extend_from_slice(&[0x01, 0x02]); // but only 2 present

    // The body parser must report truncation rather than panic.
    let err = irig106::body::ms1553::Ms1553Body::parse(&body).unwrap_err();
    assert!(matches!(err, Irig106Error::Truncated { .. }));
}

// ---------------------------------------------------------------------------
// Time Data Format 1 (0x11, §11.2.3.2)
// ---------------------------------------------------------------------------

#[test]
fn time_day_of_year_format_decodes_bcd() {
    // CSDW: ITS=3, leap=1, day format (bit9=0), FMT=0x4 (UTC/GPS), SRC=0x1.
    let csdw: u32 = (3 << 12) | (1 << 8) | (0x4 << 4) | 0x1;
    let mut body = csdw.to_le_bytes().to_vec();
    // Word1 (Fig 11-13): TSn=5,Sn=8 (58s); Hmn=1,Tmn=2 (120 ms) => 0x5812.
    body.extend_from_slice(&0x5812u16.to_le_bytes());
    // Word2: THn=2,Hn=3 (23h); TMn=5,Mn=9 (59m) => 0x2359.
    body.extend_from_slice(&0x2359u16.to_le_bytes());
    // Word3: HDn=0,TDn=1,Dn=7 (day 17) => 0x0017.
    body.extend_from_slice(&0x0017u16.to_le_bytes());

    let PacketBody::Time(decoded) = parse_single(0x11, &body).unwrap() else {
        panic!("expected Time body");
    };
    assert_eq!(decoded.irig_time_source, 3);
    assert!(decoded.leap_year);
    assert_eq!(decoded.format, TimeFormat::UtcFromGps);
    assert_eq!(decoded.source, TimeSource::External);
    assert_eq!(
        decoded.time,
        TimeOfYear::DayOfYear {
            day_of_year: 17,
            hours: 23,
            minutes: 59,
            seconds: 58,
            milliseconds: 120,
        }
    );
    let expected = (((23u64 * 60 + 59) * 60 + 58) * 1000 + 120) * 1_000_000;
    assert_eq!(decoded.time.nanos_of_day(), expected);
}

#[test]
fn time_day_month_year_format_decodes_bcd() {
    // CSDW: month/year format (bit9=1), FMT=0x3 (RTC), SRC=0x0 (internal).
    let csdw: u32 = (1 << 9) | (0x3 << 4);
    let mut body = csdw.to_le_bytes().to_vec();
    body.extend_from_slice(&0x5812u16.to_le_bytes()); // 58s 120ms
    body.extend_from_slice(&0x2359u16.to_le_bytes()); // 23h 59m
    // Word3 (Fig 11-14): Ton=1,On=2 (Dec); TDn=2,Dn=5 (25th) => 0x1225.
    body.extend_from_slice(&0x1225u16.to_le_bytes());
    // Word4: OYn=2,HYn=0,TYn=2,Yn=3 (2023) => 0x2023.
    body.extend_from_slice(&0x2023u16.to_le_bytes());

    let PacketBody::Time(decoded) = parse_single(0x11, &body).unwrap() else {
        panic!("expected Time body");
    };
    assert_eq!(decoded.format, TimeFormat::RealTimeClock);
    assert_eq!(decoded.source, TimeSource::Internal);
    assert_eq!(
        decoded.time,
        TimeOfYear::DayMonthYear {
            day: 25,
            month: 12,
            year: 2023,
            hours: 23,
            minutes: 59,
            seconds: 58,
            milliseconds: 120,
        }
    );
}

#[test]
fn time_truncated_body_does_not_panic() {
    let csdw: u32 = 0;
    let mut body = csdw.to_le_bytes().to_vec();
    body.extend_from_slice(&0x5812u16.to_le_bytes()); // only one word present
    let err = irig106::body::time_pkt::TimeBody::parse(&body).unwrap_err();
    assert!(matches!(err, Irig106Error::Truncated { .. }));
}

// ---------------------------------------------------------------------------
// Computer-Generated Format 1 / TMATS (0x01, §11.2.7.2)
// ---------------------------------------------------------------------------

#[test]
fn tmats_csdw_and_channel_data_sources() {
    // CSDW (Fig 11-34): ASCII (FRMT=0), no change (SRCC=0), RCCVER=0x0D (106-19).
    let csdw: u32 = 0x0D;
    let mut body = csdw.to_le_bytes().to_vec();
    let record = "G\\PN:1;\
        R-1\\DSI-1:BUS_A;R-1\\TK1-1:1;R-1\\CDT-1:1553IN;\
        R-1\\DSI-2:BUS_B;R-1\\TK1-2:2;R-1\\CDT-2:1553IN;";
    body.extend_from_slice(record.as_bytes());

    let PacketBody::Tmats(decoded) = parse_single(0x01, &body).unwrap() else {
        panic!("expected Tmats body");
    };
    assert!(!decoded.xml);
    assert!(!decoded.config_changed);
    assert_eq!(decoded.rcc_version, 0x0D);

    let attrs = decoded.attributes();
    assert!(attrs.contains(&("G\\PN", "1")));

    let sources = decoded.channel_data_sources();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].recorder_index, 1);
    assert_eq!(sources[0].source_index, 1);
    assert_eq!(sources[0].data_source_id.as_deref(), Some("BUS_A"));
    assert_eq!(sources[0].track_number.as_deref(), Some("1"));
    assert_eq!(sources[0].channel_data_type.as_deref(), Some("1553IN"));
    assert_eq!(sources[1].data_source_id.as_deref(), Some("BUS_B"));
}

// ---------------------------------------------------------------------------
// Dispatch seams (§11.2.1.3, Table 11-4)
// ---------------------------------------------------------------------------

#[test]
fn dispatch_unknown_type_is_unparsed() {
    // An unrelated data type falls back to Unparsed carrying the raw bytes.
    let body = [0xDEu8, 0xAD, 0xBE, 0xEF];
    let PacketBody::Unparsed { data_type, bytes } = parse_single(0x42, &body).unwrap() else {
        panic!("expected Unparsed body");
    };
    assert_eq!(data_type, 0x42);
    assert_eq!(bytes, body);
}

// ---------------------------------------------------------------------------
// MIL-STD-1553 Format 2 / 16PP194 (0x1A, §11.2.4.3)
// ---------------------------------------------------------------------------

use irig106::body::ms1553_fmt2::{Ms1553Format2Body, Pp194BusId};

/// Push one 16PP194 transaction (IPTS + STATUS + LENGTH + words) onto `body`.
/// `words` are the raw recorded 16-bit words (each 16PP194 word is two: the
/// high metadata/data word then the low data word).
fn push_pp194_transaction(body: &mut Vec<u8>, ipts: u64, status: u16, words: &[u16]) {
    body.extend_from_slice(&ipts.to_le_bytes());
    body.extend_from_slice(&status.to_le_bytes()); // §11.2.4.3c: STATUS first
    let length = u16::try_from(words.len() * 2).unwrap();
    body.extend_from_slice(&length.to_le_bytes()); // then LENGTH
    for w in words {
        body.extend_from_slice(&w.to_le_bytes());
    }
}

#[test]
fn pp194_full_transaction_decodes_iph_status_and_words() {
    // §11.2.4.3a CSDW: MSGCOUNT occupies all 32 bits; one transaction here.
    let csdw: u32 = 1;
    let mut body = csdw.to_le_bytes().to_vec();
    // Six 16PP194 words = twelve 16-bit words. The first (high) word of each
    // pair carries BUS ID(15-13)/GAP(12-10)/W(9)/P(8)/data-hi(7-0).
    // Word 1 (Command 1): BUS ID=111 (CIU Left Bus A), GAP=010, no errors,
    // RIU addr=0x3 / subaddr=0x5 (data bits 24-17 = 0x35), data=0xABCD.
    let hi = (0b111 << 13) | (0b010 << 10) | 0x35;
    let words = [
        hi, 0xABCD, // Command (1)
        0x0000, 0x1111, // Command (1) Echo
        0x0000, 0x2222, // Command (2)
        0x0000, 0x3333, // Command (3) GO/NOGO
        0x0000, 0x4444, // Command (4) GO/NOGO Echo
        0x0000, 0x5555, // Status
    ];
    // STATUS word (Fig 11-23): all clear (no error).
    push_pp194_transaction(&mut body, 0x0000_0000_00AB_CDEF, 0x0000, &words);

    let PacketBody::Ms1553Pp194(decoded) = parse_single(0x1A, &body).unwrap() else {
        panic!("expected Ms1553Pp194 body");
    };
    assert_eq!(decoded.transaction_count, 1);
    assert_eq!(decoded.transactions.len(), 1);

    let t = &decoded.transactions[0];
    assert_eq!(t.timestamp, 0x0000_0000_00AB_CDEF);
    assert_eq!(t.length_bytes, 24); // 0x18, a complete transaction
    assert!(!t.status.any_error());
    assert_eq!(t.words.len(), 12);

    let pp = t.pp194_words();
    assert_eq!(pp.len(), 6);
    let cmd1 = pp[0];
    assert_eq!(cmd1.bus_id(), Pp194BusId::CiuLeftBusA);
    assert_eq!(cmd1.gap_code(), 0b010);
    assert!(!cmd1.manchester_error());
    assert!(!cmd1.parity_error());
    assert_eq!(cmd1.riu_address(), 0x3);
    assert_eq!(cmd1.riu_subaddress(), 0x5);
    assert_eq!(cmd1.data(), 0xABCD);
    assert_eq!(cmd1.data_word(), 0x35_ABCD);
}

#[test]
fn pp194_status_word_flags_match_figure_11_23() {
    // TE=15, RE=14, TM=13, SE=6, EE=3.
    let csdw: u32 = 1;
    let mut body = csdw.to_le_bytes().to_vec();
    let status = (1 << 15) | (1 << 14) | (1 << 13) | (1 << 6) | (1 << 3);
    push_pp194_transaction(&mut body, 0, status, &[0x0000, 0x0001]);

    let PacketBody::Ms1553Pp194(decoded) = parse_single(0x1A, &body).unwrap() else {
        panic!("expected Ms1553Pp194 body");
    };
    let s = decoded.transactions[0].status;
    assert!(s.transaction_error());
    assert!(s.reset());
    assert!(s.message_timeout());
    assert!(s.status_error());
    assert!(s.echo_error());
    assert!(s.any_error());
}

#[test]
fn pp194_word_error_bits_decode() {
    let csdw: u32 = 1;
    let mut body = csdw.to_le_bytes().to_vec();
    // High word with Manchester (bit 9) and parity (bit 8) errors set.
    let hi = (1 << 9) | (1 << 8);
    push_pp194_transaction(&mut body, 0, 0, &[hi, 0xFFFF]);

    let PacketBody::Ms1553Pp194(decoded) = parse_single(0x1A, &body).unwrap() else {
        panic!("expected Ms1553Pp194 body");
    };
    let w = decoded.transactions[0].pp194_words()[0];
    assert!(w.manchester_error());
    assert!(w.parity_error());
    assert_eq!(w.data(), 0xFFFF);
}

#[test]
fn pp194_bus_id_table_matches_figure_11_24() {
    let cases = [
        (0b000u8, Pp194BusId::IncompleteTransaction),
        (0b001, Pp194BusId::ResponseBusB),
        (0b010, Pp194BusId::ResponseBusA),
        (0b011, Pp194BusId::ResponseBusAandB),
        (0b100, Pp194BusId::CiuRightBusB),
        (0b101, Pp194BusId::CiuRightBusA),
        (0b110, Pp194BusId::CiuLeftBusB),
        (0b111, Pp194BusId::CiuLeftBusA),
    ];
    for (bits, expected) in cases {
        assert_eq!(Pp194BusId::from_bits(bits), expected);
    }
}

#[test]
fn pp194_odd_length_word_is_rejected() {
    let csdw: u32 = 1;
    let mut body = csdw.to_le_bytes().to_vec();
    body.extend_from_slice(&0u64.to_le_bytes()); // IPTS
    body.extend_from_slice(&0u16.to_le_bytes()); // STATUS
    body.extend_from_slice(&3u16.to_le_bytes()); // odd LENGTH
    body.extend_from_slice(&[0xAA, 0xBB, 0xCC]);

    let err = parse_single(0x1A, &body).unwrap_err();
    assert!(matches!(err, Irig106Error::BadField { field, .. } if field.contains("length")));
}

#[test]
fn pp194_truncated_words_do_not_panic() {
    let csdw: u32 = 1; // claims one transaction
    let mut body = csdw.to_le_bytes().to_vec();
    body.extend_from_slice(&0u64.to_le_bytes()); // IPTS
    body.extend_from_slice(&0u16.to_le_bytes()); // STATUS
    body.extend_from_slice(&24u16.to_le_bytes()); // LENGTH says 24 bytes
    body.extend_from_slice(&[0x01, 0x02]); // but only 2 present

    let err = Ms1553Format2Body::parse(&body).unwrap_err();
    assert!(matches!(err, Irig106Error::Truncated { .. }));
}

#[test]
fn pp194_multiple_transactions_in_one_packet() {
    let csdw: u32 = 2;
    let mut body = csdw.to_le_bytes().to_vec();
    let full = [
        0x0000u16, 0x1111, 0x0000, 0x2222, 0x0000, 0x3333, 0x0000, 0x4444, 0x0000, 0x5555, 0x0000,
        0x6666,
    ];
    push_pp194_transaction(&mut body, 0x10, 0x0000, &full);
    push_pp194_transaction(&mut body, 0x20, 0x8000, &full); // second flags TE

    let PacketBody::Ms1553Pp194(decoded) = parse_single(0x1A, &body).unwrap() else {
        panic!("expected Ms1553Pp194 body");
    };
    assert_eq!(decoded.transactions.len(), 2);
    assert_eq!(decoded.transactions[0].timestamp, 0x10);
    assert!(!decoded.transactions[0].status.any_error());
    assert_eq!(decoded.transactions[1].timestamp, 0x20);
    assert!(decoded.transactions[1].status.transaction_error());
}

// ---------------------------------------------------------------------------
// ARINC 429 Format 0 (0x38, §11.2.8)
// ---------------------------------------------------------------------------

/// Push one ARINC 429 message entry (4-byte IPH + 4-byte word) onto `body`
/// (§11.2.8.2, Table 11-32), both little-endian.
#[cfg(feature = "arinc429")]
fn push_arinc429_message(body: &mut Vec<u8>, iph: u32, word: u32) {
    body.extend_from_slice(&iph.to_le_bytes());
    body.extend_from_slice(&word.to_le_bytes());
}

#[cfg(feature = "arinc429")]
#[test]
fn arinc429_two_messages_decode_iph_and_word() {
    use irig106::BusSpeed;

    // §11.2.8.1 CSDW: message count = 2 (bits 0-15).
    let mut body = 2u32.to_le_bytes().to_vec();
    // Message 1: gap_time=0x000F0 (bits 0-19), high speed (bit 21), bus 3.
    let iph1 = 0x0000_00F0 | (1 << 21) | (0x03 << 24);
    // Conventional label 0o205 is the bit-reversed on-wire low byte.
    let word1 = u32::from(0o205u8.reverse_bits());
    push_arinc429_message(&mut body, iph1, word1);
    // Message 2: gap_time=0x00010, low speed, parity+format error, bus 1.
    let iph2 = 0x0000_0010 | (1 << 22) | (1 << 23) | (0x01 << 24);
    let word2 = u32::from(0o107u8.reverse_bits());
    push_arinc429_message(&mut body, iph2, word2);

    let PacketBody::Arinc429(decoded) = parse_single(0x38, &body).unwrap() else {
        panic!("expected Arinc429 body");
    };
    assert_eq!(decoded.message_count, 2);
    assert_eq!(decoded.messages.len(), 2);

    let m1 = &decoded.messages[0];
    assert_eq!(m1.gap_time, 0x0000_00F0);
    assert_eq!(m1.bus_speed, BusSpeed::High);
    assert!(!m1.parity_error);
    assert!(!m1.format_error);
    assert_eq!(m1.bus_num, 3);
    assert_eq!(m1.word.label(), 0o205);

    let m2 = &decoded.messages[1];
    assert_eq!(m2.gap_time, 0x0000_0010);
    assert_eq!(m2.bus_speed, BusSpeed::Low);
    assert!(m2.parity_error);
    assert!(m2.format_error);
    assert_eq!(m2.bus_num, 1);
    assert_eq!(m2.word.label(), 0o107);
}

#[cfg(feature = "arinc429")]
#[test]
fn arinc429_truncated_message_does_not_panic() {
    // CSDW claims 2 messages but only one full entry is present.
    let mut body = 2u32.to_le_bytes().to_vec();
    push_arinc429_message(&mut body, 0, 0x0000_00AB);
    body.extend_from_slice(&[0x00, 0x00, 0x00]); // partial second entry

    let err = parse_single(0x38, &body).unwrap_err();
    assert!(matches!(err, Irig106Error::Truncated { .. }));
}

/// The committed synthetic recording (`testdata/ch10/arinc429_sample.ch10`,
/// regenerated by `cargo run -p irig106 --example gen_arinc429_sample`) decodes
/// into the expected `0x38` packets, words, and per-channel labels (§11.2.8).
#[cfg(feature = "arinc429")]
#[test]
fn arinc429_committed_fixture_decodes() {
    use std::collections::BTreeSet;

    use irig106::{PacketBody, parse_body};

    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/ch10/arinc429_sample.ch10"
    );
    let bytes = std::fs::read(path).expect("read committed ARINC 429 fixture");

    let mut packets = 0u32;
    let mut words = 0u32;
    let mut channels: Vec<(u16, BTreeSet<u8>)> = Vec::new();
    for packet in irig106::Ch10File::new(&bytes).packets() {
        let channel_id = packet.header().channel_id;
        if let Ok(PacketBody::Arinc429(body)) = parse_body(packet.header(), packet.body()) {
            packets += 1;
            words += u32::try_from(body.messages.len()).unwrap_or(u32::MAX);
            let idx = if let Some(i) = channels.iter().position(|(id, _)| *id == channel_id) {
                i
            } else {
                channels.push((channel_id, BTreeSet::new()));
                channels.len() - 1
            };
            for message in &body.messages {
                channels[idx].1.insert(message.word.label());
            }
        }
    }

    assert_eq!(packets, 2, "two 0x38 packets");
    assert_eq!(words, 5, "five ARINC 429 words across both packets");
    assert_eq!(channels.len(), 2, "two ARINC 429 channels");
    // Channel 0x0310: labels 0o203 and 0o204 (the repeated 0o203 dedupes).
    assert_eq!(channels[0].0, 0x0310);
    assert_eq!(
        channels[0].1.iter().copied().collect::<Vec<_>>(),
        vec![0o203, 0o204]
    );
    // Channel 0x0320: labels 0o107 and 0o310.
    assert_eq!(channels[1].0, 0x0320);
    assert_eq!(
        channels[1].1.iter().copied().collect::<Vec<_>>(),
        vec![0o107, 0o310]
    );
}

/// Real-recording smoke test: only runs when `BUSLIFT_ARINC429_CH10` points at
/// a readable `.ch10` file. CI has no such file, so it skips gracefully. It
/// asserts the scan does not panic and that the recording contains at least one
/// ARINC 429 (`0x38`) packet decoded into messages.
#[cfg(feature = "arinc429")]
#[test]
fn arinc429_real_recording_smoke_test_when_present() {
    use irig106::{PacketBody, parse_body};

    let Ok(path) = std::env::var("BUSLIFT_ARINC429_CH10") else {
        eprintln!("BUSLIFT_ARINC429_CH10 unset; skipping real-recording smoke test");
        return;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!("cannot read {path}; skipping real-recording smoke test");
        return;
    };

    let mut arinc429_packets = 0u64;
    let mut arinc429_words = 0u64;
    for packet in irig106::Ch10File::new(&bytes).packets() {
        if let Ok(PacketBody::Arinc429(body)) = parse_body(packet.header(), packet.body()) {
            arinc429_packets += 1;
            arinc429_words += u64::try_from(body.messages.len()).unwrap_or(u64::MAX);
        }
    }
    assert!(
        arinc429_packets > 0,
        "expected at least one 0x38 packet in {path}, found none"
    );
    assert!(arinc429_words > 0, "expected at least one ARINC 429 word");
}
