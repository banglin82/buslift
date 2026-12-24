//! Discrete (bit-field) data interpretation (§2.4.5.3).
//!
//! ARINC 429 discrete words pack independent bit-fields into the data field.
//! Bit assignment starts with the least significant bit of the word and
//! continues towards the most significant bit available (§2.3.3.7.1), i.e.
//! from bit 11 upward. No engineering scaling applies; this module extracts a
//! contiguous bit-field plus the validity status.
//!
//! The SSM (bits 30-31) reports data validity under
//! [`Ssm::from_bits(WordKind::Discrete, ..)`](crate::ssm::Ssm::from_bits):
//! `00 = Verified Data / NormalOperation`, `01 = NoComputedData`,
//! `10 = FunctionalTest`, `11 = FailureWarning` (§2.4.5.3).

use crate::engineering::{Validity, extract_field};
use crate::error::{Arinc429Error, Result};
use crate::ssm::{Ssm, WordKind};
use crate::word::Arinc429Word;

/// Lowest on-wire bit of the data field (§2.4.3).
const DATA_FIELD_LSB: u8 = 11;

/// Highest on-wire bit usable for discrete data (§2.4.3); bit 29 is the top of
/// the data field.
const DATA_FIELD_MSB: u8 = 29;

/// A discrete bit-field extracted from a word, with its validity (§2.4.5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiscreteField {
    /// The extracted bits, right-justified (the field LSB is bit 0 here).
    pub bits: u32,
    /// The decoded sign/status matrix (§2.4.5.3).
    pub ssm: Ssm,
}

impl DiscreteField {
    /// Returns whether the data is usable, derived from the SSM (§2.4.5).
    #[must_use]
    pub const fn validity(self) -> Validity {
        Validity::from_ssm(self.ssm)
    }
}

/// Extracts the contiguous discrete bit-field `[lsb..=msb]` plus the SSM
/// (§2.4.5.3).
///
/// `lsb`/`msb` are on-wire bit numbers; both must lie in the data field
/// (bits 11-29) with `lsb <= msb`. The returned `bits` are right-justified so
/// the on-wire `lsb` becomes bit 0 of the result.
///
/// # Errors
/// Returns [`Arinc429Error::BadField`] if the span is outside bits 11-29 or
/// `lsb > msb`.
pub fn extract(word: Arinc429Word, lsb: u8, msb: u8) -> Result<DiscreteField> {
    if lsb < DATA_FIELD_LSB || msb > DATA_FIELD_MSB || lsb > msb {
        return Err(Arinc429Error::BadField {
            field: "discrete_span",
            value: u32::from(lsb),
            reason: "discrete field must lie within data-field bits 11-29 with lsb <= msb",
        });
    }
    Ok(DiscreteField {
        bits: extract_field(word.raw(), lsb, msb),
        ssm: Ssm::from_bits(WordKind::Discrete, word.ssm_bits()),
    })
}

/// Extracts a single discrete bit at on-wire bit number `n` (§2.4.5.3).
///
/// # Errors
/// Returns [`Arinc429Error::BadField`] if `n` is outside the data field
/// (bits 11-29).
pub fn bit(word: Arinc429Word, n: u8) -> Result<bool> {
    Ok(extract(word, n, n)?.bits == 1)
}

/// Returns the whole 19-bit discrete data field (bits 11-29) plus the SSM
/// (§2.4.5.3).
#[must_use]
pub fn decode_raw(word: Arinc429Word) -> DiscreteField {
    DiscreteField {
        bits: word.data_field(),
        ssm: Ssm::from_bits(WordKind::Discrete, word.ssm_bits()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_contiguous_field() {
        // Place 0b101 at on-wire bits 11-13 (u32 bits 10-12).
        let raw = 0b101u32 << 10;
        let word = Arinc429Word::from_u32(raw).with_correct_parity();
        let f = extract(word, 11, 13).unwrap();
        assert_eq!(f.bits, 0b101);
        assert_eq!(f.ssm, Ssm::NormalOperation);
    }

    #[test]
    fn single_bit_access() {
        let raw = 1u32 << 14; // on-wire bit 15
        let word = Arinc429Word::from_u32(raw).with_correct_parity();
        assert!(bit(word, 15).unwrap());
        assert!(!bit(word, 11).unwrap());
    }

    #[test]
    fn ssm_failure_warning_for_discrete() {
        // SSM 0b11 = Failure Warning for discrete words.
        let raw = 0b11u32 << 29;
        let word = Arinc429Word::from_u32(raw).with_correct_parity();
        let f = decode_raw(word);
        assert_eq!(f.ssm, Ssm::FailureWarning);
        assert_eq!(f.validity(), Validity::Invalid);
    }

    #[test]
    fn rejects_out_of_range_span() {
        let word = Arinc429Word::from_u32(0);
        assert!(extract(word, 9, 12).is_err());
        assert!(extract(word, 11, 30).is_err());
        assert!(extract(word, 20, 11).is_err());
    }
}
