//! Minimal parser for the databustools "simple" ARINC 429 ICD CSV format, used
//! to map labels to engineering [`ParameterDef`]s for `decode-arinc429`.
//!
//! The format is a `;`-separated CSV whose first line is a version tag
//! (e.g. `V3;;;…`) and whose second line is the column header:
//!
//! ```text
//! Name;Unit;Comment;Label[oct];SDI;Ignore SSM;MSB pos (0 based);Length;Encoding;Enumdef;Coefficient 0;Coefficient 1
//! ```
//!
//! Each subsequent row defines one parameter. Bit positions are **0-based** in
//! this file (bit 0 = on-wire bit 1). For ARINC 429 BNR (§2.4.5.2) the sign is
//! on-wire bit 29, so a row with `MSB pos = 28` and `Length = 18` covers
//! on-wire bits 12..=29 (sign at 29, magnitude 12..=28). We translate that to
//! the crate's 1-based `msb`/`lsb` magnitude bounds. `Coefficient 1` is the
//! per-LSB resolution.
//!
//! Only `BNR`/`UBNR` encodings are interpreted; `BCD`/`Enum`/`Disc` rows are
//! reported as skipped (out of scope for this v1 numeric-telemetry tool).

#[cfg(feature = "arinc429")]
use anyhow::{Context, Result, bail};
#[cfg(feature = "arinc429")]
use arinc_429::engineering::ParameterDef;
#[cfg(feature = "arinc429")]
use arinc_429::ssm::WordKind;
#[cfg(feature = "arinc429")]
use std::collections::BTreeMap;

/// One ICD parameter: a label-keyed engineering definition plus its (runtime)
/// name and units. Units are kept here as owned strings because
/// [`ParameterDef`] only accepts `&'static str`.
#[cfg(feature = "arinc429")]
#[derive(Debug, Clone)]
pub struct IcdEntry {
    /// Conventional ARINC 429 label value (the same value [`arinc_429::Arinc429Word::label`] returns).
    pub label: u8,
    /// Human-readable parameter name from the ICD.
    pub name: String,
    /// Engineering units string from the ICD (may be empty).
    pub unit: String,
    /// Decode definition (BNR/UBNR). Its `units` field is always `None`; use [`IcdEntry::unit`].
    pub def: ParameterDef,
}

/// A loaded ICD: parameters keyed by label, with the count of rows skipped
/// because their encoding is unsupported.
#[cfg(feature = "arinc429")]
#[derive(Debug, Default, Clone)]
pub struct Icd {
    /// Parameters by label (first definition wins on duplicate labels).
    pub by_label: BTreeMap<u8, IcdEntry>,
    /// Number of rows skipped due to unsupported encodings (BCD/Enum/Disc).
    pub skipped_unsupported: usize,
}

/// Parse a single databustools "simple" ICD CSV file into [`IcdEntry`] rows.
///
/// Returns an error if the file cannot be read or a numeric field is malformed;
/// rows with unsupported encodings are returned via the `skipped` out-count.
#[cfg(feature = "arinc429")]
pub fn load_csv(path: &str, skipped: &mut usize) -> Result<Vec<IcdEntry>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading ICD {path}"))?;
    parse_csv(&text, path, skipped)
}

/// Parse databustools "simple" ICD CSV text. Split out from [`load_csv`] for
/// testability.
#[cfg(feature = "arinc429")]
pub fn parse_csv(text: &str, src: &str, skipped: &mut usize) -> Result<Vec<IcdEntry>> {
    let mut entries = Vec::new();
    let mut header_seen = false;
    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            continue;
        }
        // Skip the version tag line (e.g. "V3;;;…").
        if !header_seen && line.starts_with('V') && line.contains(';') {
            continue;
        }
        let cols: Vec<&str> = line.split(';').collect();
        if !header_seen {
            // The first non-version row is the column header.
            if cols.first().map(|c| c.trim()) == Some("Name") {
                header_seen = true;
                continue;
            }
            // No version line and no recognizable header: treat as header anyway.
            header_seen = true;
            continue;
        }
        if cols.len() < 12 {
            bail!(
                "{src}:{}: expected >=12 columns, got {}",
                lineno + 1,
                cols.len()
            );
        }
        let name = cols[0].trim();
        let unit = cols[1].trim();
        let label_oct = cols[3].trim();
        let msb_pos = cols[6].trim();
        let length = cols[7].trim();
        let encoding = cols[8].trim().to_ascii_uppercase();
        let coeff1 = cols[11].trim();

        if name.is_empty() || label_oct.is_empty() {
            continue;
        }

        let label = u8::from_str_radix(label_oct, 8)
            .with_context(|| format!("{src}:{}: bad octal label {label_oct:?}", lineno + 1))?;

        match encoding.as_str() {
            "BNR" | "UBNR" => {
                let m0: u8 = msb_pos
                    .parse()
                    .with_context(|| format!("{src}:{}: bad MSB pos {msb_pos:?}", lineno + 1))?;
                let len: u8 = length
                    .parse()
                    .with_context(|| format!("{src}:{}: bad Length {length:?}", lineno + 1))?;
                let res: f64 = coeff1.parse().with_context(|| {
                    format!("{src}:{}: bad Coefficient 1 {coeff1:?}", lineno + 1)
                })?;
                let (msb, lsb, signed) = bnr_bits(&encoding, m0, len).with_context(|| {
                    format!(
                        "{src}:{}: invalid bit field (MSB {m0}, Length {len})",
                        lineno + 1
                    )
                })?;
                let def = ParameterDef::new(WordKind::Bnr, msb, lsb, res, signed, None)
                    .map_err(|e| anyhow::anyhow!("{src}:{}: {e}", lineno + 1))?;
                entries.push(IcdEntry {
                    label,
                    name: name.to_string(),
                    unit: unit.to_string(),
                    def,
                });
            }
            _ => *skipped += 1,
        }
    }
    Ok(entries)
}

/// Translate a databustools 0-based `MSB pos`/`Length` into the crate's 1-based
/// `(msb, lsb, signed)` magnitude bounds.
///
/// For `BNR` the on-wire sign bit is `MSB pos + 1` (bit 29 in the canonical
/// case), so the magnitude MSB is `MSB pos` (1-based) and the LSB is
/// `MSB pos - Length + 2`. For `UBNR` there is no sign bit: the magnitude spans
/// `Length` bits with MSB at `MSB pos + 1` (1-based).
#[cfg(feature = "arinc429")]
fn bnr_bits(encoding: &str, m0: u8, len: u8) -> Result<(u8, u8, bool)> {
    if len == 0 {
        bail!("Length must be >= 1");
    }
    if encoding == "UBNR" {
        let msb = m0.checked_add(1).context("MSB pos overflow")?;
        let lsb = m0
            .checked_add(2)
            .context("MSB pos overflow")?
            .checked_sub(len)
            .context("Length exceeds MSB pos")?;
        Ok((msb, lsb, false))
    } else {
        // Signed BNR: sign occupies on-wire bit m0+1; magnitude MSB = m0 (1-based).
        let msb = m0;
        let lsb = m0
            .checked_add(2)
            .context("MSB pos overflow")?
            .checked_sub(len)
            .context("Length exceeds MSB pos")?;
        Ok((msb, lsb, true))
    }
}

/// Load and merge one or more ICD CSV files. On duplicate labels the first
/// definition wins; a note is written to stderr.
#[cfg(feature = "arinc429")]
pub fn load_many(paths: &[String]) -> Result<Icd> {
    let mut icd = Icd::default();
    for path in paths {
        let rows = load_csv(path, &mut icd.skipped_unsupported)?;
        for entry in rows {
            if let Some(existing) = icd.by_label.get(&entry.label) {
                if existing.name != entry.name {
                    eprintln!(
                        "note: label 0o{:o} already mapped to {:?}; ignoring {:?} from {}",
                        entry.label, existing.name, entry.name, path
                    );
                }
                continue;
            }
            icd.by_label.insert(entry.label, entry);
        }
    }
    Ok(icd)
}

#[cfg(all(test, feature = "arinc429"))]
mod tests {
    use super::*;

    #[test]
    fn bnr_bits_rejects_overflowing_msb_pos() {
        for encoding in ["BNR", "UBNR"] {
            for m0 in [254, 255] {
                assert!(bnr_bits(encoding, m0, 8).is_err(), "{encoding} {m0}");
            }
        }
    }
}
