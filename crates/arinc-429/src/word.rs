//! The ARINC 429 32-bit word and its field accessors.
//!
//! ARINC Specification 429 transmits information in 32-bit words. Bits are
//! numbered `1..=32` where **bit 1 is the least-significant bit** and **bit 32
//! is the most-significant bit** (§2.1.4). [`Arinc429Word`] stores the word in
//! a `u32` with on-wire bit `n` placed at `u32` bit `n - 1`, and exposes
//! infallible accessors for each field:
//!
//! | Bits  | Field            | Accessor                         |
//! |-------|------------------|----------------------------------|
//! | 1-8   | Label            | [`Arinc429Word::label`] (§2.6.1.4) |
//! | 9-10  | SDI              | [`Arinc429Word::sdi`] (§2.4.4)     |
//! | 11-29 | Data field       | [`Arinc429Word::data_field`] (§2.4.3) |
//! | 29    | BNR sign         | [`Arinc429Word::sign_bit`] (§2.4.5.2) |
//! | 30-31 | SSM              | [`Arinc429Word::ssm_bits`] (§2.4.5) |
//! | 32    | Parity (odd)     | [`Arinc429Word::parity_bit`] (§2.4.6) |

/// A single ARINC 429 32-bit word (§2.1.4).
///
/// The wrapped `u32` stores on-wire bit `n` (`1..=32`) at bit position `n - 1`,
/// so bit 1 (the first bit transmitted, the label LSB) is the `u32` LSB and
/// bit 32 (parity) is the `u32` MSB. All accessors are infallible pure bit
/// operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Arinc429Word(pub u32);

impl Arinc429Word {
    /// Mask selecting the 19-bit data field (on-wire bits 11-29, §2.4.3).
    const DATA_FIELD_MASK: u32 = 0x0007_FFFF;

    /// Bit index (0-based, within the `u32`) of on-wire bit 29 — the BNR sign
    /// bit (§2.4.5.2).
    const SIGN_BIT_INDEX: u32 = 28;

    /// Bit index (0-based, within the `u32`) of on-wire bit 32 — the parity
    /// bit (§2.4.6).
    const PARITY_BIT_INDEX: u32 = 31;

    /// Constructs a word from a raw `u32` where bit `n` is stored at position
    /// `n - 1` (bit 1 = LSB).
    #[must_use]
    pub const fn from_u32(value: u32) -> Self {
        Self(value)
    }

    /// Constructs a word from four little-endian bytes as transmitted on the
    /// wire.
    ///
    /// The first byte carries on-wire bits 1-8 (the label), matching the
    /// little-endian storage convention used throughout the workspace.
    #[must_use]
    pub const fn from_le_bytes(bytes: [u8; 4]) -> Self {
        Self(u32::from_le_bytes(bytes))
    }

    /// Returns the word as four little-endian bytes.
    #[must_use]
    pub const fn to_le_bytes(self) -> [u8; 4] {
        self.0.to_le_bytes()
    }

    /// Returns the raw 32-bit word (bit 1 = LSB).
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Returns the conventional 8-bit label (on-wire bits 1-8, §2.6.1.4).
    ///
    /// The label is transmitted least-significant-bit first: "the least
    /// significant bit of the word is the most significant bit of the label."
    /// The conventional label value (written as three octal digits, e.g.
    /// `0o310`) is therefore the **bit-reversed** on-wire low byte. Use
    /// [`Arinc429Word::raw_label_bits`] for the unreversed on-wire bits.
    #[must_use]
    pub const fn label(self) -> u8 {
        ((self.0 & 0xFF) as u8).reverse_bits()
    }

    /// Returns the raw on-wire label bits (on-wire bits 1-8) without the
    /// reversal applied by [`Arinc429Word::label`] (§2.6.1.4).
    #[must_use]
    pub const fn raw_label_bits(self) -> u8 {
        (self.0 & 0xFF) as u8
    }

    /// Returns the 2-bit source/destination identifier (on-wire bits 9-10,
    /// §2.4.4), with bit 9 as the SDI LSB.
    #[must_use]
    pub const fn sdi(self) -> u8 {
        ((self.0 >> 8) & 0b11) as u8
    }

    /// Returns the 19-bit data field (on-wire bits 11-29, §2.4.3).
    ///
    /// This is the generalized data field spanning bits 11-29 inclusive. For
    /// BNR numeric data, bit 29 (the most significant bit of this span) is the
    /// sign and bits 11-28 carry the magnitude (§2.4.5.2); for BCD it carries
    /// packed decimal digits (§2.4.5.1). The interpreter modules slice this
    /// value further. The returned value is right-justified (on-wire bit 11 is
    /// the LSB of the result).
    #[must_use]
    pub const fn data_field(self) -> u32 {
        (self.0 >> 10) & Self::DATA_FIELD_MASK
    }

    /// Returns the BNR sign bit (on-wire bit 29, §2.4.5.2).
    ///
    /// `true` indicates the bit is set. For BNR words this is the sign of the
    /// two's-complement magnitude; for other word kinds bit 29 is simply the
    /// most significant data bit.
    #[must_use]
    pub const fn sign_bit(self) -> bool {
        (self.0 >> Self::SIGN_BIT_INDEX) & 1 == 1
    }

    /// Returns the 2-bit sign/status matrix field (on-wire bits 30-31,
    /// §2.4.5), with bit 30 as the SSM LSB.
    ///
    /// The meaning of these bits depends on the word kind; see
    /// [`crate::ssm`].
    #[must_use]
    pub const fn ssm_bits(self) -> u8 {
        ((self.0 >> 29) & 0b11) as u8
    }

    /// Returns the transmitted parity bit (on-wire bit 32, §2.4.6).
    #[must_use]
    pub const fn parity_bit(self) -> bool {
        (self.0 >> Self::PARITY_BIT_INDEX) & 1 == 1
    }

    /// Returns `true` iff the 32-bit word has odd parity overall (§2.4.6).
    ///
    /// ARINC 429 uses odd parity: a correctly formed word has an odd number of
    /// `1` bits across all 32 bits (the parity bit is chosen to make it so).
    #[must_use]
    pub const fn check_parity(self) -> bool {
        self.0.count_ones() % 2 == 1
    }

    /// Returns a copy of this word with on-wire bit 32 set so the whole word
    /// has correct odd parity (§2.4.6).
    ///
    /// The lower 31 bits are preserved; only the parity bit is recomputed.
    #[must_use]
    pub const fn with_correct_parity(self) -> Self {
        let body = self.0 & 0x7FFF_FFFF;
        if body.count_ones().is_multiple_of(2) {
            Self(body | (1 << Self::PARITY_BIT_INDEX))
        } else {
            Self(body)
        }
    }

    /// Sets on-wire bit 32 in place so the whole word has correct odd parity
    /// (§2.4.6).
    pub const fn set_correct_parity(&mut self) {
        *self = self.with_correct_parity();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_reverses_on_wire_low_byte() {
        // On-wire low byte 0b1000_1100 reverses to 0b0011_0001.
        let word = Arinc429Word::from_u32(0b1000_1100);
        assert_eq!(word.raw_label_bits(), 0b1000_1100);
        assert_eq!(word.label(), 0b0011_0001);
    }

    #[test]
    fn known_octal_label_round_trips_through_reversal() {
        // Conventional label 0o310 = 0b1100_1000. On the wire it is bit
        // reversed to 0b0001_0011; decoding that on-wire byte must recover
        // 0o310.
        let conventional: u8 = 0o310;
        assert_eq!(conventional, 0b1100_1000);
        let on_wire = conventional.reverse_bits();
        let word = Arinc429Word::from_u32(u32::from(on_wire));
        assert_eq!(word.label(), conventional);
    }

    #[test]
    fn sdi_extracts_bits_9_and_10() {
        // Place 0b10 into bits 9-10 (u32 bits 8-9).
        let word = Arinc429Word::from_u32(0b10 << 8);
        assert_eq!(word.sdi(), 0b10);
    }

    #[test]
    fn data_field_spans_bits_11_through_29() {
        // All 19 data bits set: bits 11..=29 -> u32 bits 10..=28.
        let raw = Arinc429Word::DATA_FIELD_MASK << 10;
        let word = Arinc429Word::from_u32(raw);
        assert_eq!(word.data_field(), Arinc429Word::DATA_FIELD_MASK);
        // The data field does not bleed into the SSM (bits 30-31) or parity.
        assert_eq!(word.ssm_bits(), 0);
        assert!(!word.parity_bit());
        // Bit 29 (sign) is the top of the data span and must be set here.
        assert!(word.sign_bit());
    }

    #[test]
    fn sign_bit_is_on_wire_bit_29() {
        let word = Arinc429Word::from_u32(1 << 28);
        assert!(word.sign_bit());
        assert_eq!(word.data_field(), 1 << 18);
    }

    #[test]
    fn ssm_bits_extract_bits_30_and_31() {
        let word = Arinc429Word::from_u32(0b11 << 29);
        assert_eq!(word.ssm_bits(), 0b11);
        assert!(!word.parity_bit());
    }

    #[test]
    fn parity_bit_is_on_wire_bit_32() {
        let word = Arinc429Word::from_u32(1 << 31);
        assert!(word.parity_bit());
    }

    #[test]
    fn check_parity_detects_odd_and_even() {
        // Single set bit -> odd parity.
        assert!(Arinc429Word::from_u32(0b1).check_parity());
        // Two set bits -> even parity.
        assert!(!Arinc429Word::from_u32(0b11).check_parity());
        // Zero -> even parity.
        assert!(!Arinc429Word::from_u32(0).check_parity());
    }

    #[test]
    fn with_correct_parity_yields_odd_parity() {
        // Even-population body: parity bit must be set.
        let even_body = Arinc429Word::from_u32(0b11);
        let fixed = even_body.with_correct_parity();
        assert!(fixed.check_parity());
        assert!(fixed.parity_bit());

        // Odd-population body: parity bit must stay clear.
        let odd_body = Arinc429Word::from_u32(0b1);
        let fixed = odd_body.with_correct_parity();
        assert!(fixed.check_parity());
        assert!(!fixed.parity_bit());
    }

    #[test]
    fn with_correct_parity_preserves_lower_31_bits() {
        let word = Arinc429Word::from_u32(0x1234_5678);
        let fixed = word.with_correct_parity();
        assert_eq!(fixed.raw() & 0x7FFF_FFFF, 0x1234_5678 & 0x7FFF_FFFF);
        assert!(fixed.check_parity());
    }

    #[test]
    fn set_correct_parity_matches_with_correct_parity() {
        let mut word = Arinc429Word::from_u32(0b11);
        let expected = word.with_correct_parity();
        word.set_correct_parity();
        assert_eq!(word, expected);
        assert!(word.check_parity());
    }

    #[test]
    fn le_bytes_round_trip() {
        let bytes = [0x12, 0x34, 0x56, 0x78];
        let word = Arinc429Word::from_le_bytes(bytes);
        assert_eq!(word.raw(), u32::from_le_bytes(bytes));
        assert_eq!(word.to_le_bytes(), bytes);
        // The first wire byte carries the label bits.
        assert_eq!(word.raw_label_bits(), 0x12);
    }
}
