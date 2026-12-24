//! The ARINC 429 label (on-wire bits 1-8, §2.6.1.4).
//!
//! The label identifies the information carried by a word (the data type and
//! parameter). By convention it is written and tabulated as three octal
//! digits (for example `310` for present latitude). The numeric value stored
//! here is the **conventional** label — i.e. the value returned by
//! [`crate::word::Arinc429Word::label`], after the on-wire bit reversal has
//! been undone.

use crate::error::{Arinc429Error, Result};

/// An ARINC 429 label in its conventional (already bit-reversed) 8-bit form
/// (§2.6.1.4).
///
/// [`Display`](core::fmt::Display) renders the value as three octal digits to
/// match the way labels are tabulated in the ARINC 429 specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Label(u8);

impl Label {
    /// Wraps a conventional 8-bit label value.
    #[must_use]
    pub const fn new(value: u8) -> Self {
        Self(value)
    }

    /// Returns the conventional 8-bit label value.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    /// Parses a label written as octal digits, e.g. `"310"` (§2.6.1.4).
    ///
    /// Accepts one to three octal digits; the value must fit in eight bits
    /// (octal `000`..=`377`). Returns [`Arinc429Error::InvalidLabel`] for
    /// empty input, non-octal characters, or out-of-range values.
    pub fn from_octal_str(input: &str) -> Result<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(Arinc429Error::InvalidLabel {
                input: input.to_owned(),
                reason: "empty label",
            });
        }
        if !trimmed
            .bytes()
            .all(|b| b.is_ascii_digit() && b != b'8' && b != b'9')
        {
            return Err(Arinc429Error::InvalidLabel {
                input: input.to_owned(),
                reason: "label must contain only octal digits 0-7",
            });
        }
        match u8::from_str_radix(trimmed, 8) {
            Ok(value) => Ok(Self(value)),
            Err(_) => Err(Arinc429Error::InvalidLabel {
                input: input.to_owned(),
                reason: "octal value does not fit in eight bits (max 377)",
            }),
        }
    }
}

impl core::fmt::Display for Label {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:03o}", self.0)
    }
}

impl From<u8> for Label {
    fn from(value: u8) -> Self {
        Self(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_as_three_octal_digits() {
        assert_eq!(Label::new(0o310).to_string(), "310");
        assert_eq!(Label::new(0).to_string(), "000");
        assert_eq!(Label::new(0o7).to_string(), "007");
        assert_eq!(Label::new(0o377).to_string(), "377");
    }

    #[test]
    fn parses_octal_string() {
        assert_eq!(Label::from_octal_str("310").unwrap().as_u8(), 0o310);
        assert_eq!(Label::from_octal_str("0").unwrap().as_u8(), 0);
        assert_eq!(Label::from_octal_str("377").unwrap().as_u8(), 0o377);
    }

    #[test]
    fn octal_string_round_trips_through_display() {
        for raw in 0u8..=255 {
            let label = Label::new(raw);
            let text = label.to_string();
            assert_eq!(Label::from_octal_str(&text).unwrap(), label);
        }
    }

    #[test]
    fn rejects_invalid_input() {
        assert!(Label::from_octal_str("").is_err());
        assert!(Label::from_octal_str("8").is_err());
        assert!(Label::from_octal_str("9").is_err());
        assert!(Label::from_octal_str("400").is_err());
        assert!(Label::from_octal_str("xyz").is_err());
    }

    #[test]
    fn from_u8_matches_new() {
        assert_eq!(Label::from(0o123u8), Label::new(0o123));
    }
}
