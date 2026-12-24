//! Engineering-unit conversion for decoded ARINC 429 parameters (§2.4.6).
//!
//! ARINC Characteristic 429 administers the units, ranges, resolutions and
//! significant-bit counts for every parameter carried on the bus (§2.4.6).
//! This module models that per-parameter information as a small, `Copy`
//! [`ParameterDef`] and the decoded result as an [`EngineeringValue`]. The
//! per-kind decoders in [`crate::bnr`], [`crate::bcd`] and [`crate::discrete`]
//! consume a [`ParameterDef`] to turn a raw [`crate::word::Arinc429Word`] into
//! a scaled engineering value.
//!
//! For binary (BNR) parameters the standard prescribes two's-complement
//! fractional notation (§2.4.6): the most significant data bit represents one
//! half of the parameter's positive full-scale value, and each successive bit
//! halves that weight. Equivalently the per-LSB `resolution` equals
//! `max_value / 2^num_significant_bits`. A [`ParameterDef`] can be built either
//! from an explicit per-LSB resolution ([`ParameterDef::bnr_with_resolution`])
//! or from a positive full-scale `max_value` ([`ParameterDef::bnr_from_max`]).
//!
//! This module intentionally ships only a *minimal* set of example parameter
//! definitions ([`examples`]) sufficient to drive the handbook's worked
//! examples and the golden tests; it is **not** a comprehensive ARINC 429
//! label database.

use crate::error::{Arinc429Error, Result};
use crate::ssm::{Ssm, WordKind};

/// Largest valid on-wire bit number (the parity bit is bit 32, §2.1.4).
const MAX_BIT: u8 = 32;

/// On-wire bit number of the BNR sign bit (§2.4.5.2).
const SIGN_BIT_NUMBER: u8 = 29;

/// Lowest on-wire bit number of the data field (§2.4.3).
const DATA_FIELD_LSB: u8 = 11;

/// Extracts the contiguous on-wire field `[lsb..=msb]`, right-justified.
///
/// On-wire bit `n` is stored at `u32` bit `n - 1` (§2.1.4). Callers must pass
/// `1 <= lsb <= msb <= 32`; under that contract the shift and mask cannot
/// overflow. Shared by the [`crate::bnr`], [`crate::bcd`] and
/// [`crate::discrete`] decoders.
pub(crate) fn extract_field(raw: u32, lsb: u8, msb: u8) -> u32 {
    let width = u32::from(msb - lsb + 1);
    let shift = u32::from(lsb - 1);
    let mask = if width >= 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    };
    (raw >> shift) & mask
}

/// BNR accuracy status for bit 11 of a numeric word (§2.4.5.2).
///
/// Bit 11 reports measurement accuracy only in BNR words not exceeding 17 data
/// bits; it is opt-in via [`ParameterDef::has_accuracy_bit`] so it never
/// corrupts the value of wider parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Accuracy {
    /// Nominal accuracy (bit 11 = `0`).
    Nominal,
    /// Degraded accuracy (bit 11 = `1`).
    Degraded,
}

impl Accuracy {
    /// Maps the raw bit-11 value to an [`Accuracy`] (§2.4.5.2).
    #[must_use]
    pub const fn from_bit(set: bool) -> Self {
        if set {
            Accuracy::Degraded
        } else {
            Accuracy::Nominal
        }
    }
}

/// Whether a decoded value should be treated as usable, derived from the SSM
/// (§2.4.5).
///
/// `No Computed Data` and `Failure Warning` both denote invalid data
/// (§2.4.5); every other status is treated as valid (functional-test data is
/// present and structurally valid, just produced under test).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Validity {
    /// The decoded value is usable.
    Valid,
    /// The source reported the value as invalid (No Computed Data / Failure
    /// Warning).
    Invalid,
}

impl Validity {
    /// Derives validity from a decoded [`Ssm`] (§2.4.5).
    #[must_use]
    pub const fn from_ssm(ssm: Ssm) -> Self {
        match ssm {
            Ssm::NoComputedData | Ssm::FailureWarning => Validity::Invalid,
            _ => Validity::Valid,
        }
    }
}

/// Describes how to interpret one ARINC 429 parameter (§2.4.6).
///
/// The struct is a plain `Copy` value with no allocation. `msb` and `lsb` are
/// on-wire bit numbers (`1..=32`, bit 1 = LSB) bounding the significant data
/// field; for signed BNR they bound the magnitude bits **excluding** the sign
/// bit 29 (§2.4.5.2), while unsigned BNR may use bit 29. `resolution` is the
/// engineering value of one least-significant bit (BNR) or one
/// least-significant decimal digit (BCD).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterDef {
    /// Word kind this parameter is encoded in (§2.4.5).
    pub kind: WordKind,
    /// On-wire bit number of the most significant data bit (`1..=32`).
    pub msb: u8,
    /// On-wire bit number of the least significant data bit (`1..=32`).
    pub lsb: u8,
    /// Engineering value of one LSB (BNR) or one least-significant digit (BCD).
    pub resolution: f64,
    /// Whether the parameter carries a sign (bit 29 for BNR, SSM for BCD).
    pub signed: bool,
    /// Optional engineering units string (e.g. `"deg"`, `"nmi"`, `"ft"`).
    pub units: Option<&'static str>,
    /// Whether bit 11 is the BNR accuracy bit rather than data (§2.4.5.2).
    pub has_accuracy_bit: bool,
}

impl ParameterDef {
    /// Builds a [`ParameterDef`] from an explicit per-LSB `resolution`.
    ///
    /// Validates that `lsb <= msb`, both are in `1..=32`, and `resolution` is
    /// finite and non-negative; otherwise returns [`Arinc429Error::BadField`].
    pub fn new(
        kind: WordKind,
        msb: u8,
        lsb: u8,
        resolution: f64,
        signed: bool,
        units: Option<&'static str>,
    ) -> Result<Self> {
        let def = Self {
            kind,
            msb,
            lsb,
            resolution,
            signed,
            units,
            has_accuracy_bit: false,
        };
        def.validate()?;
        Ok(def)
    }

    /// Builds a signed BNR [`ParameterDef`] from a positive full-scale
    /// `max_value` (§2.4.6).
    ///
    /// The per-LSB resolution is `max_value / 2^num_significant_bits`, matching
    /// the rule that the most significant data bit equals one half of the
    /// positive full-scale value (§2.4.6). `msb`/`lsb` bound the magnitude bits
    /// (exclude the sign bit 29).
    pub fn bnr_from_max(
        msb: u8,
        lsb: u8,
        max_value: f64,
        units: Option<&'static str>,
    ) -> Result<Self> {
        if !(max_value.is_finite() && max_value > 0.0) {
            return Err(Arinc429Error::BadField {
                field: "max_value",
                value: 0,
                reason: "positive full-scale value must be finite and > 0",
            });
        }
        let mut def = Self {
            kind: WordKind::Bnr,
            msb,
            lsb,
            resolution: 0.0,
            signed: true,
            units,
            has_accuracy_bit: false,
        };
        def.validate()?;
        let n = def.num_significant_bits();
        // `n` is in 1..=32 here (validated), so 2^n is exactly representable in
        // f64 and the division cannot overflow.
        #[allow(
            clippy::cast_precision_loss,
            reason = "n <= 32, so 2^n is exact in f64"
        )]
        let denom = (1u64 << n) as f64;
        def.resolution = max_value / denom;
        Ok(def)
    }

    /// Builds a BNR [`ParameterDef`] from an explicit per-LSB resolution.
    ///
    /// Convenience wrapper over [`ParameterDef::new`] fixing
    /// [`WordKind::Bnr`] and `signed = true`.
    pub fn bnr_with_resolution(
        msb: u8,
        lsb: u8,
        resolution: f64,
        units: Option<&'static str>,
    ) -> Result<Self> {
        Self::new(WordKind::Bnr, msb, lsb, resolution, true, units)
    }

    /// Marks bit 11 as the BNR accuracy bit (§2.4.5.2) and returns `self`.
    ///
    /// Use this only for BNR parameters whose `lsb` is `>= 12`, so bit 11 is
    /// not also a data bit.
    #[must_use]
    pub const fn with_accuracy_bit(mut self) -> Self {
        self.has_accuracy_bit = true;
        self
    }

    /// Returns the number of significant bits in the field (`msb - lsb + 1`),
    /// or 0 for an inverted span.
    #[must_use]
    pub fn num_significant_bits(self) -> u32 {
        if self.msb < self.lsb {
            0
        } else {
            u32::from(self.msb - self.lsb) + 1
        }
    }

    /// Validates the bit span against the on-wire word layout (§2.4.3).
    ///
    /// Checks `1 <= lsb <= msb`, `msb <= 32`, and—for BNR—that the magnitude
    /// field stays within the data field (bits 11-29) and, when signed, below
    /// the sign bit 29 (§2.4.5.2). Returns [`Arinc429Error::BadField`] on violation.
    pub fn validate(&self) -> Result<()> {
        if self.lsb == 0 || self.msb == 0 {
            return Err(Arinc429Error::BadField {
                field: "bit_span",
                value: u32::from(self.lsb),
                reason: "bit numbers are 1-based (must be >= 1)",
            });
        }
        if self.lsb > self.msb {
            return Err(Arinc429Error::BadField {
                field: "bit_span",
                value: u32::from(self.lsb),
                reason: "lsb must not exceed msb",
            });
        }
        if self.msb > MAX_BIT {
            return Err(Arinc429Error::BadField {
                field: "msb",
                value: u32::from(self.msb),
                reason: "msb must be <= 32",
            });
        }
        if !self.resolution.is_finite() || self.resolution < 0.0 {
            return Err(Arinc429Error::BadField {
                field: "resolution",
                value: 0,
                reason: "resolution must be finite and non-negative",
            });
        }
        if matches!(self.kind, WordKind::Bnr) {
            if self.lsb < DATA_FIELD_LSB {
                return Err(Arinc429Error::BadField {
                    field: "lsb",
                    value: u32::from(self.lsb),
                    reason: "BNR magnitude must start at data-field bit 11 or above",
                });
            }
            if self.signed && self.msb >= SIGN_BIT_NUMBER {
                return Err(Arinc429Error::BadField {
                    field: "msb",
                    value: u32::from(self.msb),
                    reason: "signed BNR magnitude must end below the sign bit 29",
                });
            }
            if self.msb > SIGN_BIT_NUMBER {
                return Err(Arinc429Error::BadField {
                    field: "msb",
                    value: u32::from(self.msb),
                    reason: "BNR magnitude must end within the data field (bit 29)",
                });
            }
            if self.has_accuracy_bit && self.lsb <= DATA_FIELD_LSB {
                return Err(Arinc429Error::BadField {
                    field: "lsb",
                    value: u32::from(self.lsb),
                    reason: "accuracy bit occupies bit 11; magnitude lsb must be >= 12",
                });
            }
        }
        Ok(())
    }
}

/// A decoded engineering value with its status (§2.4.5, §2.4.6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineeringValue {
    /// The scaled engineering value (already signed).
    pub value: f64,
    /// The decoded sign/status matrix (§2.4.5).
    pub ssm: Ssm,
    /// The parameter's engineering units, if known.
    pub units: Option<&'static str>,
    /// Whether the value is usable, derived from the SSM (§2.4.5).
    pub validity: Validity,
}

impl EngineeringValue {
    /// Constructs an [`EngineeringValue`], deriving [`Validity`] from `ssm`.
    #[must_use]
    pub const fn new(value: f64, ssm: Ssm, units: Option<&'static str>) -> Self {
        Self {
            value,
            ssm,
            units,
            validity: Validity::from_ssm(ssm),
        }
    }

    /// Returns `true` iff the value is usable (§2.4.5).
    #[must_use]
    pub const fn is_valid(self) -> bool {
        matches!(self.validity, Validity::Valid)
    }
}

/// A minimal, illustrative set of [`ParameterDef`]s for the handbook worked
/// examples and golden tests (§2.4.6).
///
/// This is **not** a comprehensive ARINC 429 label database; it exists only to
/// drive the documented examples.
pub mod examples {
    use super::{ParameterDef, Result};
    use crate::ssm::WordKind;

    /// Angular parameter in two's-complement fractional "semicircle" notation
    /// (§2.4.6): full-scale `+1` semicircle = 180 degrees, 18 magnitude bits
    /// (bits 11-28), sign in bit 29. Resolution = `180 / 2^18` degrees per LSB.
    ///
    /// # Errors
    /// Never fails for these fixed, valid parameters; returns the validation
    /// error only if the constants are ever made invalid.
    pub fn semicircle_angle_deg() -> Result<ParameterDef> {
        ParameterDef::bnr_from_max(28, 11, 180.0, Some("deg"))
    }

    /// Barometric altitude, range 0..131072 ft, resolution 1 ft, 17 magnitude
    /// bits (bits 12-28), sign in bit 29 (§2.4.6 altitude example).
    ///
    /// # Errors
    /// As [`semicircle_angle_deg`].
    pub fn altitude_ft() -> Result<ParameterDef> {
        ParameterDef::bnr_with_resolution(28, 12, 1.0, Some("ft"))
    }

    /// DME distance as a 5-digit BCD parameter (§2.4.5.1 worked example),
    /// least-significant digit weight 0.01 nmi (decimal point is
    /// parameter-specific per ARINC Characteristic 429).
    ///
    /// # Errors
    /// As [`semicircle_angle_deg`].
    pub fn dme_distance_nmi() -> Result<ParameterDef> {
        ParameterDef::new(WordKind::Bcd, 29, 11, 0.01, true, Some("nmi"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bnr_from_max_matches_half_msb_rule() {
        // 18 magnitude bits, full scale 180 deg: resolution = 180 / 2^18.
        let def = ParameterDef::bnr_from_max(28, 11, 180.0, Some("deg")).unwrap();
        assert_eq!(def.num_significant_bits(), 18);
        let expected = 180.0_f64 / f64::from(1u32 << 18);
        assert!((def.resolution - expected).abs() < f64::EPSILON);
    }

    #[test]
    fn validate_rejects_bnr_spanning_sign_bit() {
        // msb at the sign bit (29) is invalid for a BNR magnitude.
        assert!(ParameterDef::bnr_with_resolution(29, 11, 1.0, None).is_err());
    }

    #[test]
    fn unsigned_bnr_may_use_bit_29() {
        let def = ParameterDef::new(WordKind::Bnr, 29, 11, 1.0, false, None).unwrap();
        assert_eq!(def.num_significant_bits(), 19);
        assert!(ParameterDef::new(WordKind::Bnr, 30, 11, 1.0, false, None).is_err());
    }

    #[test]
    fn significant_bits_of_unvalidated_spans_do_not_panic() {
        let mut def = ParameterDef::bnr_with_resolution(28, 11, 1.0, None).unwrap();
        (def.msb, def.lsb) = (11, 28);
        assert_eq!(def.num_significant_bits(), 0);
        (def.msb, def.lsb) = (255, 0);
        assert_eq!(def.num_significant_bits(), 256);
    }

    #[test]
    fn validate_rejects_inverted_span() {
        assert!(ParameterDef::new(WordKind::Bcd, 11, 20, 1.0, false, None).is_err());
    }

    #[test]
    fn validity_tracks_ssm() {
        assert_eq!(Validity::from_ssm(Ssm::NormalOperation), Validity::Valid);
        assert_eq!(Validity::from_ssm(Ssm::FunctionalTest), Validity::Valid);
        assert_eq!(Validity::from_ssm(Ssm::NoComputedData), Validity::Invalid);
        assert_eq!(Validity::from_ssm(Ssm::FailureWarning), Validity::Invalid);
    }

    #[test]
    fn accuracy_bit_requires_lsb_above_11() {
        let def = ParameterDef::bnr_with_resolution(28, 11, 1.0, None)
            .unwrap()
            .with_accuracy_bit();
        assert!(def.validate().is_err());
        let ok = ParameterDef::bnr_with_resolution(28, 12, 1.0, None)
            .unwrap()
            .with_accuracy_bit();
        assert!(ok.validate().is_ok());
    }
}
