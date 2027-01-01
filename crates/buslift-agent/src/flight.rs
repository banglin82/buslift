//! Flight identifiers and the verbatim per-flight Chapter 10 packet archive.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::output::create_file;

/// Format `secs` since the Unix epoch as `YYYYMMDDTHHMMSSZ` (UTC).
pub(crate) fn utc_flight_id_from_secs(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Civil-from-days (proleptic Gregorian), after Howard Hinnant.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

/// The current UTC time as a flight identifier (`YYYYMMDDTHHMMSSZ`).
pub(crate) fn utc_flight_id_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    utc_flight_id_from_secs(secs)
}

/// The flight identifier for the `seq`-th flight (1-based) of an aircraft:
/// `base` (or the start time) for the first, `<name>-002`, `-003`, ... after.
pub(crate) fn flight_id_for_seq(base: Option<&str>, start_utc: &str, seq: u32) -> String {
    let name = base.unwrap_or(start_utc);
    if seq <= 1 {
        name.to_string()
    } else {
        format!("{name}-{seq:03}")
    }
}

/// Verbatim Chapter 11 packet archive: every reassembled packet is appended
/// as received, so the file is a lossless `.ch10` of the flight.
pub(crate) struct RawCh10Archive {
    writer: BufWriter<File>,
}

impl std::fmt::Debug for RawCh10Archive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawCh10Archive").finish_non_exhaustive()
    }
}

impl RawCh10Archive {
    pub(crate) fn create(path: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            writer: create_file(path)?,
        })
    }

    pub(crate) fn write_packet(&mut self, bytes: &[u8]) -> anyhow::Result<()> {
        self.writer.write_all(bytes)?;
        Ok(())
    }

    pub(crate) fn flush(&mut self) -> anyhow::Result<()> {
        self.writer.flush()?;
        Ok(())
    }
}

impl Drop for RawCh10Archive {
    fn drop(&mut self) {
        let _ = self.writer.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_flight_ids_format_known_instants() {
        assert_eq!(utc_flight_id_from_secs(0), "19700101T000000Z");
        assert_eq!(utc_flight_id_from_secs(1_798_731_005), "20261231T153005Z");
        assert_eq!(utc_flight_id_from_secs(951_782_400), "20000229T000000Z");
        assert_eq!(utc_flight_id_now().len(), 16);
    }

    #[test]
    fn flight_ids_get_a_sequence_suffix_after_the_first() {
        assert_eq!(flight_id_for_seq(Some("sortie-01"), "T", 1), "sortie-01");
        assert_eq!(
            flight_id_for_seq(Some("sortie-01"), "T", 2),
            "sortie-01-002"
        );
        assert_eq!(
            flight_id_for_seq(None, "20261231T153000Z", 1),
            "20261231T153000Z"
        );
        assert_eq!(
            flight_id_for_seq(None, "20261231T153000Z", 2),
            "20261231T153000Z-002"
        );
    }
}
