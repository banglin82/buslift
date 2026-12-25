//! Binary (BNR) numeric data interpretation (§2.4.5.2, §2.4.6).
//!
//! ARINC 429 BNR words carry numeric data in **two's-complement fractional
//! notation** (§2.4.6): the magnitude occupies bits 11-28, the sign is bit 29
//! (`0 = Plus/North/East/Right/To/Above`, `1 = Minus/South/West/Left/From/
//! Below`, §2.4.5.2), and the sign/status matrix lives in bits 30-31. The most
//! significant data bit represents one half of the parameter's positive
//! full-scale value, so the per-LSB `resolution` is
//! `max_value / 2^num_significant_bits` (§2.4.6).
//!
//! Two entry points are provided:
//! - [`decode_raw`] reads the whole 19-bit data field (bits 11-29) as a
//!   sign-extended two's-complement integer plus the [`Ssm`]; it needs no
//!   [`ParameterDef`].
//! - [`decode`] applies a [`ParameterDef`] to extract the magnitude bits,
//!   reinstate the sign and scale to engineering units, returning an
//!   [`EngineeringValue`].
//!
//! Functional-test data conventionally indicates ~1/8 of positive full scale
//! (§2.4.5.2); this module reports the decoded value as-is and surfaces the
//! `FunctionalTest` status via the [`Ssm`] rather than special-casing it.

use crate::engineering::{Accuracy, EngineeringValue, ParameterDef, extract_field};
use crate::error::{Arinc429Error, Result};
use crate::ssm::{Ssm, WordKind};
use crate::word::Arinc429Word;

/// On-wire bit number of the accuracy bit / data-field LSB (§2.4.5.2).
const ACCURACY_BIT_NUMBER: u8 = 11;

/// Width in bits of the full data field (on-wire bits 11-29, §2.4.3).
const DATA_FIELD_BITS: u32 = 19;

/// A BNR value decoded from a single word (§2.4.5.2).
///
/// `signed_field` is the two's-complement integer formed by the magnitude
/// bits and the bit-29 sign; `negative` mirrors the sign bit. `accuracy` is
/// `Some` only when decoded against a [`ParameterDef`] with
/// [`ParameterDef::has_accuracy_bit`] set (§2.4.5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BnrValue {
    /// Signed two's-complement field value (sign from bit 29).
    pub signed_field: i32,
    /// Whether the value is negative (bit 29 set, §2.4.5.2).
    pub negative: bool,
    /// The decoded sign/status matrix (§2.4.5.2).
    pub ssm: Ssm,
    /// Optional measurement-accuracy flag from bit 11 (§2.4.5.2).
    pub accuracy: Option<Accuracy>,
}

/// Decodes the raw BNR data field without a [`ParameterDef`] (§2.4.5.2).
///
/// Treats on-wire bits 11-29 as a single 19-bit two's-complement integer
/// (bit 29 is the sign) and reports the [`Ssm`] under [`WordKind::Bnr`]. This
/// is infallible: every 19-bit pattern maps to a value in
/// `-2^18 ..= 2^18 - 1`.
#[must_use]
pub fn decode_raw(word: Arinc429Word) -> BnrValue {
    let field = word.data_field();
    let negative = word.sign_bit();
    // `field` is a 19-bit value (<= 0x7_FFFF), well within `i32`; the
    // sign-extension subtracts 2^19 when the top bit (bit 29) is set.
    #[allow(
        clippy::cast_possible_wrap,
        reason = "field is a 19-bit value, never wraps i32"
    )]
    let unsigned = field as i32;
    let signed_field = if negative {
        unsigned - (1i32 << DATA_FIELD_BITS)
    } else {
        unsigned
    };
    BnrValue {
        signed_field,
        negative,
        ssm: Ssm::from_bits(WordKind::Bnr, word.ssm_bits()),
        accuracy: None,
    }
}

/// Decodes a BNR value against a [`ParameterDef`] (§2.4.5.2, §2.4.6).
///
/// Extracts the magnitude bits `[lsb..=msb]`, reinstates the sign from bit 29
/// as a two's-complement quantity if the parameter is signed, and—when
/// [`ParameterDef::has_accuracy_bit`] is set—reads bit 11 as the accuracy
/// flag (§2.4.5.2).
///
/// # Errors
/// Returns [`Arinc429Error::BadField`] if `def.kind` is not [`WordKind::Bnr`]
/// or the bit span is invalid.
pub fn decode_value(word: Arinc429Word, def: &ParameterDef) -> Result<BnrValue> {
    if !matches!(def.kind, WordKind::Bnr) {
        return Err(Arinc429Error::BadField {
            field: "kind",
            value: 0,
            reason: "decode_value requires a BNR ParameterDef",
        });
    }
    def.validate()?;

    let n = def.num_significant_bits();
    let magnitude = extract_field(word.raw(), def.lsb, def.msb);
    let negative = def.signed && word.sign_bit();
    // `n <= 19` (validated: lsb >= 11, msb <= 29), so 2^n fits in i32 and the
    // magnitude is at most 2^n - 1; the subtraction stays well within i32.
    #[allow(
        clippy::cast_possible_wrap,
        reason = "magnitude has n <= 19 bits, never wraps i32"
    )]
    let unsigned = magnitude as i32;
    let signed_field = if negative {
        unsigned - (1i32 << n)
    } else {
        unsigned
    };

    let accuracy = if def.has_accuracy_bit {
        let bit11 = extract_field(word.raw(), ACCURACY_BIT_NUMBER, ACCURACY_BIT_NUMBER) == 1;
        Some(Accuracy::from_bit(bit11))
    } else {
        None
    };

    Ok(BnrValue {
        signed_field,
        negative,
        ssm: Ssm::from_bits(WordKind::Bnr, word.ssm_bits()),
        accuracy,
    })
}

/// Decodes a BNR word to a scaled [`EngineeringValue`] (§2.4.5.2, §2.4.6).
///
/// The engineering value is `signed_field * resolution`. The result's
/// [`crate::engineering::Validity`] is derived from the [`Ssm`].
///
/// # Errors
/// Returns [`Arinc429Error::BadField`] for a non-BNR or malformed
/// [`ParameterDef`], or if the scaled value is not finite.
pub fn decode(word: Arinc429Word, def: &ParameterDef) -> Result<EngineeringValue> {
    let decoded = decode_value(word, def)?;
    // `signed_field` magnitude is below 2^19, exactly representable in f64,
    // so this conversion is lossless.
    #[allow(
        clippy::cast_precision_loss,
        reason = "signed_field magnitude < 2^19 is exact in f64"
    )]
    let value = f64::from(decoded.signed_field) * def.resolution;
    if !value.is_finite() {
        return Err(Arinc429Error::BadField {
            field: "value",
            value: 0,
            reason: "scaled BNR value is not finite",
        });
    }
    Ok(EngineeringValue::new(value, decoded.ssm, def.units))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engineering::Validity;

    /// Builds a BNR word: 18-bit magnitude in bits 11-28, sign in bit 29, SSM
    /// in bits 30-31, with correct parity.
    fn bnr_word(magnitude: u32, negative: bool, ssm_bits: u8) -> Arinc429Word {
        let mut raw = (magnitude & 0x0003_FFFF) << 10;
        if negative {
            raw |= 1 << 28;
        }
        raw |= u32::from(ssm_bits & 0b11) << 29;
        Arinc429Word::from_u32(raw).with_correct_parity()
    }

    #[test]
    fn decode_raw_positive_and_negative() {
        // +1 LSB: magnitude 1, sign 0.
        let pos = bnr_word(1, false, 0b11);
        let v = decode_raw(pos);
        assert_eq!(v.signed_field, 1);
        assert!(!v.negative);
        assert_eq!(v.ssm, Ssm::NormalOperation);

        // -1: full 19-bit field all ones is two's-complement -1.
        let neg = bnr_word(0x0003_FFFF, true, 0b11);
        let v = decode_raw(neg);
        assert_eq!(v.signed_field, -1);
        assert!(v.negative);
    }

    #[test]
    fn decode_scales_by_resolution() {
        // 18 magnitude bits, full scale 180 deg -> resolution 180 / 2^18.
        let def = ParameterDef::bnr_from_max(28, 11, 180.0, Some("deg")).unwrap();
        let res = 180.0_f64 / f64::from(1u32 << 18);

        // Half scale: only the MSB (bit 28) set -> magnitude 2^17 -> 90 deg.
        let word = bnr_word(1 << 17, false, 0b11);
        let ev = decode(word, &def).unwrap();
        assert!((ev.value - 90.0).abs() < 1e-6);
        assert_eq!(ev.units, Some("deg"));
        assert!(ev.is_valid());

        // -90 deg: sign set, magnitude 2^17 -> signed -2^17.
        let word = bnr_word(1 << 17, true, 0b11);
        let ev = decode(word, &def).unwrap();
        assert!((ev.value + 90.0).abs() < 1e-6);

        // 1 LSB.
        let word = bnr_word(1, false, 0b11);
        let ev = decode(word, &def).unwrap();
        assert!((ev.value - res).abs() < 1e-12);
    }

    #[test]
    fn no_computed_data_marks_invalid() {
        let def = ParameterDef::bnr_from_max(28, 11, 180.0, None).unwrap();
        // SSM 0b01 = No Computed Data for BNR.
        let word = bnr_word(1 << 17, false, 0b01);
        let ev = decode(word, &def).unwrap();
        assert_eq!(ev.ssm, Ssm::NoComputedData);
        assert_eq!(ev.validity, Validity::Invalid);
        assert!(!ev.is_valid());
    }

    #[test]
    fn accuracy_bit_opt_in() {
        // 17-bit magnitude in bits 12-28, accuracy in bit 11.
        let def = ParameterDef::bnr_with_resolution(28, 12, 1.0, None)
            .unwrap()
            .with_accuracy_bit();
        // Set bit 11 (u32 bit 10) for degraded accuracy.
        let raw = (1u32 << 10) | (1u32 << 11);
        let word = Arinc429Word::from_u32(raw).with_correct_parity();
        let v = decode_value(word, &def).unwrap();
        assert_eq!(v.accuracy, Some(Accuracy::Degraded));
    }

    #[test]
    fn unsigned_bnr_with_bit_29_set_is_positive() {
        let word = Arinc429Word::from_u32((1 << 28) | (1 << 10)).with_correct_parity();
        let def = ParameterDef::new(WordKind::Bnr, 29, 11, 1.0, false, None).unwrap();
        let v = decode_value(word, &def).unwrap();
        assert!(!v.negative);
        assert_eq!(v.signed_field, (1 << 18) + 1);
        assert!((decode(word, &def).unwrap().value - 262_145.0).abs() < f64::EPSILON);

        // Bit 29 outside an unsigned span is not a sign bit either.
        let def = ParameterDef::new(WordKind::Bnr, 28, 11, 1.0, false, None).unwrap();
        assert_eq!(decode_value(word, &def).unwrap().signed_field, 1);
    }

    #[test]
    fn non_bnr_def_rejected() {
        let def = ParameterDef::new(WordKind::Bcd, 28, 11, 1.0, true, None).unwrap();
        let word = bnr_word(1, false, 0b11);
        assert!(decode_value(word, &def).is_err());
    }
}
