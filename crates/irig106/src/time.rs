//! Relative time counter (RTC) to absolute-time correlation (§11.2.1.1i).
//!
//! The 48-bit RTC is a free-running 10-MHz counter common to all channels: one
//! tick is 100 ns. On its own it is only *relative*; absolute time comes from
//! time packets (data type `0x11`) and/or secondary headers. This module turns
//! a single known `(RTC, absolute)` reference pair into a linear map from any
//! RTC value to absolute time. The reference pair is supplied by the sibling
//! time-packet parser / Chapter 10 layer.

/// RTC counter frequency in hertz (§11.2.1.1i).
pub const RTC_FREQUENCY_HZ: u64 = 10_000_000;

/// Duration of one RTC tick in nanoseconds (`1e9 / 10e6`).
pub const RTC_TICK_NANOS: u64 = 100;

/// Maximum value of the 48-bit RTC before it rolls over.
pub const RTC_MAX: u64 = (1 << 48) - 1;

/// An absolute instant expressed in nanoseconds relative to an epoch chosen by
/// the caller (typically the IEEE 1588 / GPS / TAI epoch carried by time
/// packets). Signed so RTC values *before* the reference map cleanly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AbsoluteTime {
    nanos: i128,
}

impl AbsoluteTime {
    /// Construct from a nanosecond count.
    #[must_use]
    pub const fn from_nanos(nanos: i128) -> Self {
        AbsoluteTime { nanos }
    }

    /// The nanosecond count relative to the chosen epoch.
    #[must_use]
    pub const fn nanos(self) -> i128 {
        self.nanos
    }
}

/// A linear correlation between the 48-bit RTC and absolute time, anchored on a
/// single reference `(RTC, absolute)` pair (§11.2.1.1i; consumed by the
/// Chapter 10 layer for whole-recording time correlation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeCorrelation {
    reference_rtc: u64,
    reference_time: AbsoluteTime,
}

impl TimeCorrelation {
    /// Create a correlation from a reference RTC value and its known absolute
    /// time (e.g. derived from a time packet plus the packet's RTC).
    #[must_use]
    pub const fn new(reference_rtc: u64, reference_time: AbsoluteTime) -> Self {
        TimeCorrelation {
            reference_rtc,
            reference_time,
        }
    }

    /// The reference RTC value.
    #[must_use]
    pub const fn reference_rtc(self) -> u64 {
        self.reference_rtc
    }

    /// The reference absolute time.
    #[must_use]
    pub const fn reference_time(self) -> AbsoluteTime {
        self.reference_time
    }

    /// Map an arbitrary RTC value to absolute time.
    ///
    /// Computed in 128-bit signed arithmetic so it never overflows or panics
    /// regardless of how far `rtc` is from the reference. RTC values earlier
    /// than the reference produce times before [`Self::reference_time`].
    ///
    /// Note: this is a pure linear map and does not itself detect 48-bit RTC
    /// rollover; resolve rollover by re-anchoring with a fresher reference (see
    /// [`Self::with_rollover`]).
    #[must_use]
    pub fn absolute_at(self, rtc: u64) -> AbsoluteTime {
        let delta_ticks = i128::from(rtc) - i128::from(self.reference_rtc);
        AbsoluteTime {
            nanos: self.reference_time.nanos + delta_ticks * i128::from(RTC_TICK_NANOS),
        }
    }

    /// Map an RTC value, treating the counter as forward-only modulo 2^48.
    ///
    /// If `rtc` is numerically below the reference it is assumed to have rolled
    /// over the 48-bit boundary one or more times, so the elapsed tick count is
    /// taken modulo `RTC_MAX + 1`. Use this when reading a recording forward
    /// from a single anchor.
    #[must_use]
    pub fn with_rollover(self, rtc: u64) -> AbsoluteTime {
        let modulus = i128::from(RTC_MAX) + 1;
        let raw = i128::from(rtc) - i128::from(self.reference_rtc);
        let delta_ticks = raw.rem_euclid(modulus);
        AbsoluteTime {
            nanos: self.reference_time.nanos + delta_ticks * i128::from(RTC_TICK_NANOS),
        }
    }
}
