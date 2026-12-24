//! Binary-coded-decimal (BCD) numeric data interpretation (§2.4.5.1).
//!
//! ARINC 429 BCD words pack up to five decimal digits into the data field
//! (§2.4.5.1). In the generalized BCD format the least-significant four
//! characters occupy four bits each (weights 8-4-2-1) and the most-significant
//! character is a partial 3-bit group (weights 4-2-1, range 0-7), filling
//! on-wire bits 11-29. The sign and the no-computed-data / functional-test
//! statuses are carried in the SSM (bits 30-31) via
//! [`Ssm::from_bits(WordKind::Bcd, ..)`](crate::ssm::Ssm::from_bits):
//! `00 = Plus`, `01 = NoComputedData`, `10 = FunctionalTest`, `11 = Minus`.
//!
//! A 4-bit group equal to `1111` denotes an **invalid / blank digit**
//! (§2.4.3); decoding such a group returns [`Arinc429Error::BadField`] rather
//! than producing a bogus value or panicking. Any group decoding to `1010`..=
//! `1110` (10-14) is likewise rejected as not a valid BCD digit.
//!
//! ## Worked example (§2.4.5.1, "Generalized BCD Word Format", DME DISTANCE)
//! The handbook figure encodes the five characters (MSD→LSD) `2 5 7 8 6`:
//!
//! | Char | Bits  | Weights | Value |
//! |------|-------|---------|-------|
//! | MSD  | 27-29 | 4 2 1   | `010` = 2 |
//! | #2   | 23-26 | 8 4 2 1 | `0101` = 5 |
//! | #3   | 19-22 | 8 4 2 1 | `0111` = 7 |
//! | #4   | 15-18 | 8 4 2 1 | `1000` = 8 |
//! | LSD  | 11-14 | 8 4 2 1 | `0110` = 6 |
//!
//! giving the integer `25786`; the SSM bits `00` mark it `Plus`. The decimal
//! point / units are parameter-specific per ARINC Characteristic 429 and are
//! applied by [`decode`] via the [`ParameterDef`] resolution.

use crate::engineering::{EngineeringValue, ParameterDef, extract_field};
use crate::error::{Arinc429Error, Result};
use crate::ssm::{Ssm, WordKind};
use crate::word::Arinc429Word;

/// Lowest on-wire bit of the data field (§2.4.3).
const DATA_FIELD_LSB: u8 = 11;

/// Highest on-wire bit of the data field, the BNR sign bit position (§2.4.3).
const DATA_FIELD_MSB: u8 = 29;

/// Maximum number of BCD characters in the generalized format (§2.4.5.1).
pub const MAX_BCD_DIGITS: usize = 5;

/// Bit width of a full BCD character group (§2.4.5.1).
const DIGIT_BITS: u8 = 4;

/// Raw value of a blank / invalid BCD digit (§2.4.3).
const BLANK_DIGIT: u32 = 0b1111;

/// A BCD value decoded from a single word (§2.4.5.1).
///
/// `digits` holds the decoded characters **most-significant first**; only the
/// first `num_digits` entries are meaningful. `value` is the accumulated
/// unsigned decimal integer and `negative` reflects the SSM sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BcdValue {
    /// Decoded digits, MSD-first; only `num_digits` entries are valid.
    pub digits: [u8; MAX_BCD_DIGITS],
    /// Number of valid entries in `digits`.
    pub num_digits: u8,
    /// Accumulated unsigned decimal value.
    pub value: u32,
    /// Whether the SSM sign is `Minus` (§2.4.5.1).
    pub negative: bool,
    /// The decoded sign/status matrix (§2.4.5.1).
    pub ssm: Ssm,
}

/// Decodes the standard generalized BCD data field (bits 11-29) (§2.4.5.1).
///
/// Equivalent to [`decode_field`] over the full data field; the most
/// significant character is the 3-bit group at bits 27-29.
///
/// # Errors
/// Returns [`Arinc429Error::BadField`] if any character group is the blank
/// code `1111` or otherwise exceeds 9 (§2.4.3).
pub fn decode_raw(word: Arinc429Word) -> Result<BcdValue> {
    decode_field(word, DATA_FIELD_LSB, DATA_FIELD_MSB)
}

/// Decodes BCD characters from the on-wire field `[lsb..=msb]` (§2.4.5.1).
///
/// Characters are read four bits at a time from `lsb` upward; the top group
/// may be a partial (1-3 bit) most-significant character. The SSM is taken
/// from bits 30-31 under [`WordKind::Bcd`].
///
/// # Errors
/// Returns [`Arinc429Error::BadField`] if the span is outside the data field
/// (bits 11-29), too wide for [`MAX_BCD_DIGITS`] characters, or if any
/// character group is blank (`1111`) or exceeds 9 (§2.4.3).
pub fn decode_field(word: Arinc429Word, lsb: u8, msb: u8) -> Result<BcdValue> {
    if lsb < DATA_FIELD_LSB || msb > DATA_FIELD_MSB || lsb > msb {
        return Err(Arinc429Error::BadField {
            field: "bcd_span",
            value: u32::from(lsb),
            reason: "BCD field must lie within data-field bits 11-29 with lsb <= msb",
        });
    }

    let raw = word.raw();
    // Collect digits least-significant first, then reverse into MSD-first.
    let mut lsd_first = [0u8; MAX_BCD_DIGITS];
    let mut count: usize = 0;
    let mut bit = lsb;
    while bit <= msb {
        if count >= MAX_BCD_DIGITS {
            return Err(Arinc429Error::BadField {
                field: "bcd_span",
                value: u32::from(msb),
                reason: "field holds more than five BCD characters",
            });
        }
        let group_msb = if msb - bit >= DIGIT_BITS - 1 {
            bit + DIGIT_BITS - 1
        } else {
            msb
        };
        let group = extract_field(raw, bit, group_msb);
        if group == BLANK_DIGIT {
            return Err(Arinc429Error::BadField {
                field: "bcd_digit",
                value: group,
                reason: "blank/invalid BCD digit (1111)",
            });
        }
        if group > 9 {
            return Err(Arinc429Error::BadField {
                field: "bcd_digit",
                value: group,
                reason: "BCD digit exceeds 9",
            });
        }
        // `group <= 9` so the cast to u8 is exact.
        #[allow(clippy::cast_possible_truncation, reason = "group <= 9 fits in u8")]
        let digit = group as u8;
        lsd_first[count] = digit;
        count += 1;
        bit = group_msb + 1;
    }

    // Reverse into MSD-first order and accumulate the decimal value.
    let mut digits = [0u8; MAX_BCD_DIGITS];
    let mut value: u32 = 0;
    for i in 0..count {
        let digit = lsd_first[count - 1 - i];
        digits[i] = digit;
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(u32::from(digit)))
            .ok_or(Arinc429Error::BadField {
                field: "bcd_value",
                value,
                reason: "accumulated BCD value overflowed u32",
            })?;
    }

    let ssm = Ssm::from_bits(WordKind::Bcd, word.ssm_bits());
    // `count` is at most `MAX_BCD_DIGITS` (5), so this cast is exact.
    #[allow(
        clippy::cast_possible_truncation,
        reason = "count <= MAX_BCD_DIGITS (5) fits in u8"
    )]
    let num_digits = count as u8;
    Ok(BcdValue {
        digits,
        num_digits,
        value,
        negative: matches!(ssm, Ssm::Minus),
        ssm,
    })
}

/// Decodes a BCD word to a scaled, signed [`EngineeringValue`] (§2.4.5.1).
///
/// The engineering value is `±value * resolution`, where the sign comes from
/// the SSM and `resolution` is the engineering weight of the least-significant
/// decimal digit (the implied decimal point per ARINC Characteristic 429).
///
/// # Errors
/// Returns [`Arinc429Error::BadField`] for a non-BCD [`ParameterDef`], an
/// invalid span, a blank digit, or a non-finite scaled value.
pub fn decode(word: Arinc429Word, def: &ParameterDef) -> Result<EngineeringValue> {
    if !matches!(def.kind, WordKind::Bcd) {
        return Err(Arinc429Error::BadField {
            field: "kind",
            value: 0,
            reason: "decode requires a BCD ParameterDef",
        });
    }
    def.validate()?;
    let decoded = decode_field(word, def.lsb, def.msb)?;
    // BCD value is at most 99_999 (5 digits), exactly representable in f64.
    #[allow(
        clippy::cast_precision_loss,
        reason = "value <= 99_999 is exact in f64"
    )]
    let magnitude = f64::from(decoded.value) * def.resolution;
    let value = if decoded.negative && def.signed {
        -magnitude
    } else {
        magnitude
    };
    if !value.is_finite() {
        return Err(Arinc429Error::BadField {
            field: "value",
            value: 0,
            reason: "scaled BCD value is not finite",
        });
    }
    Ok(EngineeringValue::new(value, decoded.ssm, def.units))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engineering::Validity;

    /// Builds a word from five generalized-BCD characters (MSD-first) and an
    /// SSM, with correct parity. `msd` occupies bits 27-29 (0-7).
    fn bcd_word(digits: [u8; 5], ssm_bits: u8) -> Arinc429Word {
        let [msd, d2, d3, d4, lsd] = digits;
        let mut raw = 0u32;
        raw |= u32::from(lsd & 0xF) << 10; // bits 11-14
        raw |= u32::from(d4 & 0xF) << 14; // bits 15-18
        raw |= u32::from(d3 & 0xF) << 18; // bits 19-22
        raw |= u32::from(d2 & 0xF) << 22; // bits 23-26
        raw |= u32::from(msd & 0x7) << 26; // bits 27-29 (3 bits)
        raw |= u32::from(ssm_bits & 0b11) << 29;
        Arinc429Word::from_u32(raw).with_correct_parity()
    }

    #[test]
    fn dme_distance_handbook_example() {
        // §2.4.5.1 Generalized BCD Word Format: digits 2 5 7 8 6, SSM Plus.
        let word = bcd_word([2, 5, 7, 8, 6], 0b00);
        let v = decode_raw(word).unwrap();
        assert_eq!(v.digits, [2, 5, 7, 8, 6]);
        assert_eq!(v.num_digits, 5);
        assert_eq!(v.value, 25786);
        assert_eq!(v.ssm, Ssm::Plus);
        assert!(!v.negative);
    }

    #[test]
    fn sign_from_ssm() {
        let word = bcd_word([0, 1, 2, 3, 4], 0b11); // Minus
        let v = decode_raw(word).unwrap();
        assert_eq!(v.value, 1234);
        assert_eq!(v.ssm, Ssm::Minus);
        assert!(v.negative);
    }

    #[test]
    fn blank_digit_is_error() {
        // Put 1111 into the LSD group (bits 11-14).
        let raw = 0b1111u32 << 10;
        let word = Arinc429Word::from_u32(raw).with_correct_parity();
        assert!(decode_raw(word).is_err());
    }

    #[test]
    fn engineering_applies_sign_and_resolution() {
        // resolution 0.01 -> 25786 * 0.01 = 257.86, negative under Minus.
        let def = ParameterDef::new(WordKind::Bcd, 29, 11, 0.01, true, Some("nmi")).unwrap();
        let word = bcd_word([2, 5, 7, 8, 6], 0b11); // Minus
        let ev = decode(word, &def).unwrap();
        assert!((ev.value + 257.86).abs() < 1e-9);
        assert_eq!(ev.units, Some("nmi"));
    }

    #[test]
    fn no_computed_data_marks_invalid() {
        let def = ParameterDef::new(WordKind::Bcd, 29, 11, 1.0, true, None).unwrap();
        let word = bcd_word([0, 0, 0, 0, 1], 0b01); // NoComputedData
        let ev = decode(word, &def).unwrap();
        assert_eq!(ev.ssm, Ssm::NoComputedData);
        assert_eq!(ev.validity, Validity::Invalid);
    }
}
