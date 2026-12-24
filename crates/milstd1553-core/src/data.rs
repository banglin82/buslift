//! Data word. MIL-STD-1553C §4.3.3.5.2.
//!
//! A data word carries 16 information bits with no further field structure
//! imposed by the standard; interpretation is application-defined (§4.3.2).

/// A 16-bit data word (§4.3.3.5.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DataWord(pub u16);

impl DataWord {
    /// Construct from a raw 16-bit value (all values are legal, §4.3.3.5.2.2).
    #[must_use]
    pub const fn new(value: u16) -> Self {
        Self(value)
    }

    /// The raw 16-bit value.
    #[must_use]
    pub const fn value(self) -> u16 {
        self.0
    }
}

impl From<u16> for DataWord {
    fn from(value: u16) -> Self {
        Self(value)
    }
}
