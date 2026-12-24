//! The sign/status matrix (SSM, on-wire bits 30-31, §2.4.5).
//!
//! The meaning of the two SSM bits depends on the *kind* of word being
//! transmitted, so this module pairs a [`WordKind`] selector with an [`Ssm`]
//! enum spanning the union of the per-kind meanings, and a single
//! [`Ssm::from_bits`] entry point that interprets the raw bits for a given
//! kind. The encodings are reproduced from the ARINC 429 SSM tables:
//!
//! - **BNR** numeric data (§2.4.5.2): the SSM reports hardware/data status;
//!   the data sign lives separately in bit 29
//!   ([`crate::word::Arinc429Word::sign_bit`]).
//! - **BCD** numeric data (§2.4.5.1): the SSM encodes both the data sign and
//!   the no-computed-data / functional-test statuses.
//! - **Discrete** data (§2.4.5.3): the SSM reports data validity status.

/// Which kind of ARINC 429 word an SSM field belongs to (§2.4.5).
///
/// The SSM bit patterns are interpreted differently for each kind, so callers
/// select the kind that matches the label's data type before decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WordKind {
    /// Binary (two's-complement) numeric data (§2.4.5.2).
    Bnr,
    /// Binary-coded-decimal numeric data (§2.4.5.1).
    Bcd,
    /// Discrete (bit-field) data (§2.4.5.3).
    Discrete,
}

/// A decoded sign/status matrix value (§2.4.5).
///
/// This enum is the union of the meanings across [`WordKind`]s. Use
/// [`Ssm::from_bits`] to obtain the variant appropriate to a given kind. The
/// `Plus`/`Minus` variants only arise for [`WordKind::Bcd`], where the SSM
/// carries the data sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ssm {
    /// Equipment failure or invalid data ("Failure Warning").
    FailureWarning,
    /// The source is unable to compute reliable data ("No Computed Data").
    NoComputedData,
    /// Data is the result of a functional test, not operational
    /// ("Functional Test").
    FunctionalTest,
    /// Data is valid and operational ("Normal Operation").
    NormalOperation,
    /// Positive BCD sign (North, East, Right, To, Above) — §2.4.5.1.
    Plus,
    /// Negative BCD sign (South, West, Left, From, Below) — §2.4.5.1.
    Minus,
}

impl Ssm {
    /// Interprets the raw 2-bit SSM field for the given [`WordKind`] (§2.4.5).
    ///
    /// `bits` is the value returned by
    /// [`crate::word::Arinc429Word::ssm_bits`]: bit 0 is on-wire bit 30 and
    /// bit 1 is on-wire bit 31. Only the low two bits are considered. This is
    /// infallible — every two-bit pattern maps to a defined status.
    ///
    /// Encodings (value = `bit31 << 1 | bit30`):
    ///
    /// | bits | BNR (§2.4.5.2)    | BCD (§2.4.5.1)   | Discrete (§2.4.5.3) |
    /// |------|-------------------|------------------|---------------------|
    /// | `00` | `FailureWarning`  | `Plus`           | `NormalOperation`   |
    /// | `01` | `NoComputedData`  | `NoComputedData` | `NoComputedData`    |
    /// | `10` | `FunctionalTest`  | `FunctionalTest` | `FunctionalTest`    |
    /// | `11` | `NormalOperation` | `Minus`          | `FailureWarning`    |
    #[must_use]
    pub const fn from_bits(kind: WordKind, bits: u8) -> Self {
        // Nested per-kind matches keep the spec tables side by side without
        // tripping `clippy::match_same_arms` on the values shared between
        // kinds.
        match kind {
            WordKind::Bnr => match bits & 0b11 {
                0b00 => Ssm::FailureWarning,
                0b01 => Ssm::NoComputedData,
                0b10 => Ssm::FunctionalTest,
                _ => Ssm::NormalOperation,
            },
            WordKind::Bcd => match bits & 0b11 {
                0b00 => Ssm::Plus,
                0b01 => Ssm::NoComputedData,
                0b10 => Ssm::FunctionalTest,
                _ => Ssm::Minus,
            },
            WordKind::Discrete => match bits & 0b11 {
                0b00 => Ssm::NormalOperation,
                0b01 => Ssm::NoComputedData,
                0b10 => Ssm::FunctionalTest,
                _ => Ssm::FailureWarning,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bnr_table_matches_spec() {
        assert_eq!(Ssm::from_bits(WordKind::Bnr, 0b00), Ssm::FailureWarning);
        assert_eq!(Ssm::from_bits(WordKind::Bnr, 0b01), Ssm::NoComputedData);
        assert_eq!(Ssm::from_bits(WordKind::Bnr, 0b10), Ssm::FunctionalTest);
        assert_eq!(Ssm::from_bits(WordKind::Bnr, 0b11), Ssm::NormalOperation);
    }

    #[test]
    fn bcd_table_matches_spec() {
        assert_eq!(Ssm::from_bits(WordKind::Bcd, 0b00), Ssm::Plus);
        assert_eq!(Ssm::from_bits(WordKind::Bcd, 0b01), Ssm::NoComputedData);
        assert_eq!(Ssm::from_bits(WordKind::Bcd, 0b10), Ssm::FunctionalTest);
        assert_eq!(Ssm::from_bits(WordKind::Bcd, 0b11), Ssm::Minus);
    }

    #[test]
    fn discrete_table_matches_spec() {
        assert_eq!(
            Ssm::from_bits(WordKind::Discrete, 0b00),
            Ssm::NormalOperation
        );
        assert_eq!(
            Ssm::from_bits(WordKind::Discrete, 0b01),
            Ssm::NoComputedData
        );
        assert_eq!(
            Ssm::from_bits(WordKind::Discrete, 0b10),
            Ssm::FunctionalTest
        );
        assert_eq!(
            Ssm::from_bits(WordKind::Discrete, 0b11),
            Ssm::FailureWarning
        );
    }

    #[test]
    fn high_bits_are_ignored() {
        // Only the low two bits select the status.
        assert_eq!(
            Ssm::from_bits(WordKind::Bnr, 0b1111_1100),
            Ssm::FailureWarning
        );
    }
}
