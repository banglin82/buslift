//! Time Data Packet, Format 1 body (§11.2.3.2, Figures 11-12/13/14).
//!
//! A time packet carries a channel-specific data word selecting the time
//! source/format and a date format, followed by binary-coded-decimal (BCD)
//! time words in either the "Day of year" layout (Figure 11-13, 3 words) or the
//! "Day, month, and year" layout (Figure 11-14, 4 words). Time packets have no
//! intra-packet headers. This module decodes the CSDW selectors and the BCD
//! fields into ordinary integers; mapping to an absolute epoch (which for the
//! day-of-year layout requires an externally supplied year) is left to the
//! Chapter 10 correlation layer.

use crate::bytes::{le_u16, le_u32};
use crate::error::Result;

/// Length of the time packet channel-specific data word in bytes (§11.2.3.2a).
pub const CSDW_LEN: usize = 4;

/// Time data packet format (FMT), CSDW bits 7-4 (§11.2.3.2a).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeFormat {
    /// `0x0` — IRIG-B.
    IrigB,
    /// `0x1` — IRIG-A.
    IrigA,
    /// `0x2` — IRIG-G.
    IrigG,
    /// `0x3` — real-time clock.
    RealTimeClock,
    /// `0x4` — UTC time from GPS.
    UtcFromGps,
    /// `0x5` — native GPS time.
    NativeGps,
    /// `0x6`–`0xE` — reserved.
    Reserved(u8),
    /// `0xF` — none (time packet payload is invalid).
    None,
}

impl TimeFormat {
    fn from_nibble(value: u8) -> Self {
        match value & 0x0F {
            0x0 => TimeFormat::IrigB,
            0x1 => TimeFormat::IrigA,
            0x2 => TimeFormat::IrigG,
            0x3 => TimeFormat::RealTimeClock,
            0x4 => TimeFormat::UtcFromGps,
            0x5 => TimeFormat::NativeGps,
            0xF => TimeFormat::None,
            other => TimeFormat::Reserved(other),
        }
    }
}

/// Time source (SRC), CSDW bits 3-0 (§11.2.3.2a).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeSource {
    /// `0x0` — internal (clock in the recorder).
    Internal,
    /// `0x1` — external (clock not in the recorder).
    External,
    /// `0x2` — internal from removable memory module (RMM).
    InternalRmm,
    /// `0x3`–`0xE` — reserved.
    Reserved(u8),
    /// `0xF` — none.
    None,
}

impl TimeSource {
    fn from_nibble(value: u8) -> Self {
        match value & 0x0F {
            0x0 => TimeSource::Internal,
            0x1 => TimeSource::External,
            0x2 => TimeSource::InternalRmm,
            0xF => TimeSource::None,
            other => TimeSource::Reserved(other),
        }
    }
}

/// Decoded BCD date/time, either the day-of-year or day/month/year layout
/// (§11.2.3.2b, Figures 11-13/14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeOfYear {
    /// "Day" layout (Figure 11-13): time of day plus a 1-based day of year.
    DayOfYear {
        /// Day of year, 1-366 (`HDn`/`TDn`/`Dn`).
        day_of_year: u16,
        /// Hours past midnight, 0-23 (`THn`/`Hn`).
        hours: u8,
        /// Minutes, 0-59 (`TMn`/`Mn`).
        minutes: u8,
        /// Seconds, 0-59 (`TSn`/`Sn`).
        seconds: u8,
        /// Milliseconds, 0-990 in steps of 10 (`Hmn`/`Tmn`).
        milliseconds: u16,
    },
    /// "Day, month, and year" layout (Figure 11-14).
    DayMonthYear {
        /// Day of month, 1-31 (`TDn`/`Dn`).
        day: u8,
        /// Month, 1-12 (`Ton`/`On`).
        month: u8,
        /// Full year (`OYn`/`HYn`/`TYn`/`Yn`).
        year: u16,
        /// Hours past midnight, 0-23 (`THn`/`Hn`).
        hours: u8,
        /// Minutes, 0-59 (`TMn`/`Mn`).
        minutes: u8,
        /// Seconds, 0-59 (`TSn`/`Sn`).
        seconds: u8,
        /// Milliseconds, 0-990 in steps of 10 (`Hmn`/`Tmn`).
        milliseconds: u16,
    },
}

impl TimeOfYear {
    /// Nanoseconds elapsed since midnight for this time of day.
    ///
    /// Common to both layouts; the date portion is ignored. Computed in 64-bit
    /// arithmetic with no overflow for any in-range field.
    #[must_use]
    pub fn nanos_of_day(self) -> u64 {
        let (hours, minutes, seconds, milliseconds) = match self {
            TimeOfYear::DayOfYear {
                hours,
                minutes,
                seconds,
                milliseconds,
                ..
            }
            | TimeOfYear::DayMonthYear {
                hours,
                minutes,
                seconds,
                milliseconds,
                ..
            } => (
                u64::from(hours),
                u64::from(minutes),
                u64::from(seconds),
                u64::from(milliseconds),
            ),
        };
        (((hours * 60 + minutes) * 60 + seconds) * 1000 + milliseconds) * 1_000_000
    }
}

/// A decoded Time Data Packet, Format 1 body (§11.2.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TimeBody {
    /// IRIG Time Source (ITS), CSDW bits 15-12: TCG lock/quality state.
    pub irig_time_source: u8,
    /// `true` if the date is a leap year (CSDW bit 8).
    pub leap_year: bool,
    /// Time data packet format (FMT), CSDW bits 7-4.
    pub format: TimeFormat,
    /// Time source (SRC), CSDW bits 3-0.
    pub source: TimeSource,
    /// The decoded BCD date/time.
    pub time: TimeOfYear,
}

/// Extract `width`-bit field at `shift` from a 16-bit word.
fn field(word: u16, shift: u32, width: u32) -> u16 {
    let mask = (1u16 << width) - 1;
    (word >> shift) & mask
}

impl TimeBody {
    /// Parse a Time Data Packet, Format 1 body (§11.2.3.2) from the
    /// trailer-stripped packet body bytes (CSDW + BCD time words).
    ///
    /// Selects the day-of-year or day/month/year layout from CSDW bit 9.
    /// Bounds-safe: returns [`crate::Irig106Error::Truncated`] if the body is
    /// shorter than the selected layout. Never panics. BCD nibbles are decoded
    /// as written; values outside the nominal calendar range are returned
    /// verbatim rather than rejected (the recorder owns validity).
    pub fn parse(body: &[u8]) -> Result<Self> {
        let csdw = le_u32(body, 0, "time packet CSDW")?;
        let irig_time_source = u8::try_from((csdw >> 12) & 0x0F).unwrap_or(0);
        let month_year = (csdw >> 9) & 0x1 != 0;
        let leap_year = (csdw >> 8) & 0x1 != 0;
        let format = TimeFormat::from_nibble(u8::try_from((csdw >> 4) & 0x0F).unwrap_or(0));
        let source = TimeSource::from_nibble(u8::try_from(csdw & 0x0F).unwrap_or(0));

        let word1 = le_u16(body, CSDW_LEN, "time packet word 1")?;
        let word2 = le_u16(body, CSDW_LEN + 2, "time packet word 2")?;
        let word3 = le_u16(body, CSDW_LEN + 4, "time packet word 3")?;

        // Word 1 (both layouts): tenths/hundreds of ms, units/tens of seconds.
        let milliseconds = field(word1, 4, 4) * 100 + field(word1, 0, 4) * 10;
        let seconds = byte(field(word1, 12, 3) * 10 + field(word1, 8, 4));
        // Word 2 (both layouts): units/tens of minutes, units/tens of hours.
        let minutes = byte(field(word2, 4, 3) * 10 + field(word2, 0, 4));
        let hours = byte(field(word2, 12, 2) * 10 + field(word2, 8, 4));

        let time = if month_year {
            let word4 = le_u16(body, CSDW_LEN + 6, "time packet word 4")?;
            // Word 3: units/tens of days, units/tens of months.
            let day = byte(field(word3, 4, 4) * 10 + field(word3, 0, 4));
            let month = byte(field(word3, 12, 1) * 10 + field(word3, 8, 4));
            // Word 4: units/tens/hundreds/thousands of years.
            let year = field(word4, 12, 4) * 1000
                + field(word4, 8, 4) * 100
                + field(word4, 4, 4) * 10
                + field(word4, 0, 4);
            TimeOfYear::DayMonthYear {
                day,
                month,
                year,
                hours,
                minutes,
                seconds,
                milliseconds,
            }
        } else {
            // Word 3: units/tens/hundreds of days.
            let day_of_year =
                field(word3, 8, 2) * 100 + field(word3, 4, 4) * 10 + field(word3, 0, 4);
            TimeOfYear::DayOfYear {
                day_of_year,
                hours,
                minutes,
                seconds,
                milliseconds,
            }
        };

        Ok(TimeBody {
            irig_time_source,
            leap_year,
            format,
            source,
            time,
        })
    }
}

/// Narrow a small decoded BCD value to `u8` (always in range here).
fn byte(value: u16) -> u8 {
    u8::try_from(value).unwrap_or(u8::MAX)
}
