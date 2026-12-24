//! Timing validators. MIL-STD-1553C §4.3.3.7–§4.3.3.9.
//!
//! These checks apply only when capture timestamps are available. Times are
//! expressed in nanoseconds; the standard's limits are in microseconds.

use milstd1553_core::constants::{
    INTERMESSAGE_GAP_MIN_US, NO_RESPONSE_TIMEOUT_US, RESPONSE_TIME_MAX_US, RESPONSE_TIME_MIN_US,
};

use crate::finding::{Finding, Rule, ValidationReport};

const NS_PER_US: f64 = 1000.0;

/// Validate an RT response time against the 4.0–12.0 µs window (§4.3.3.8).
///
/// `elapsed_ns` is measured from the end of the commanding word to the start
/// of the status-word sync. A response slower than the no-response time-out
/// (§4.3.3.9) is reported as a timeout instead.
#[must_use]
pub fn validate_response_time(elapsed_ns: u64) -> ValidationReport {
    let mut report = ValidationReport::new();
    #[allow(clippy::cast_precision_loss)]
    let us = elapsed_ns as f64 / NS_PER_US;
    if us >= NO_RESPONSE_TIMEOUT_US {
        report.push(
            Finding::error(Rule::ResponseTimeout)
                .with_detail(i64::try_from(elapsed_ns).unwrap_or(i64::MAX)),
        );
    } else if !(RESPONSE_TIME_MIN_US..=RESPONSE_TIME_MAX_US).contains(&us) {
        report.push(
            Finding::error(Rule::ResponseTimeWindow)
                .with_detail(i64::try_from(elapsed_ns).unwrap_or(i64::MAX)),
        );
    }
    report
}

/// Validate an intermessage gap against the 4.0 µs minimum (§4.3.3.7).
#[must_use]
pub fn validate_intermessage_gap(gap_ns: u64) -> ValidationReport {
    let mut report = ValidationReport::new();
    #[allow(clippy::cast_precision_loss)]
    let us = gap_ns as f64 / NS_PER_US;
    if us < INTERMESSAGE_GAP_MIN_US {
        report.push(
            Finding::error(Rule::IntermessageGap)
                .with_detail(i64::try_from(gap_ns).unwrap_or(i64::MAX)),
        );
    }
    report
}
