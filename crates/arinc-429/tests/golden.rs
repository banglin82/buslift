//! Golden vectors for the ARINC 429 value interpreters (§2.4.5, §2.4.6).
//!
//! Two classes of vectors are exercised:
//!
//! 1. **Handbook worked examples** — reproduced from the Avionics Handbook
//!    ARINC 429 chapter (§ citations inline), most notably the "Generalized
//!    BCD Word Format" DME DISTANCE figure (§2.4.5.1).
//! 2. **First-principles round trips** — values encoded into a word from the
//!    documented bit layout, decoded back, and asserted equal. These do not
//!    depend on reading the PDF figures and form the bulk of the correctness
//!    evidence; the arithmetic is shown in comments.

// Test helpers construct words from integer fields; the bounded casts are
// documented at each use and are not worth `u32::try_from` ceremony here.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use arinc_429::Arinc429Word;
use arinc_429::bcd;
use arinc_429::bnr;
use arinc_429::discrete;
use arinc_429::engineering::{ParameterDef, Validity};
use arinc_429::ssm::{Ssm, WordKind};

/// Builds a word by setting the given 1-based on-wire bit numbers, then fixing
/// odd parity (§2.1.4). Mirrors reading a figure bit-by-bit.
fn from_on_wire_bits(set_bits: &[u8]) -> Arinc429Word {
    let mut raw = 0u32;
    for &n in set_bits {
        assert!((1..=32).contains(&n));
        raw |= 1u32 << (n - 1);
    }
    Arinc429Word::from_u32(raw).with_correct_parity()
}

/// Encodes a signed BNR field into a word per `def`: magnitude bits at
/// `[lsb..=msb]`, sign in bit 29, SSM in bits 30-31 (§2.4.5.2).
fn encode_bnr(def: &ParameterDef, signed_field: i32, ssm_bits: u8) -> Arinc429Word {
    let n = def.num_significant_bits();
    let negative = signed_field < 0;
    // Two's-complement magnitude: for negatives the low `n` bits are
    // `signed_field + 2^n` (§2.4.6).
    let magnitude = if negative {
        (signed_field + (1i32 << n)) as u32
    } else {
        signed_field as u32
    };
    let mask = (1u32 << n) - 1;
    let mut raw = (magnitude & mask) << (def.lsb - 1);
    if negative {
        raw |= 1u32 << 28; // bit 29 sign
    }
    raw |= (u32::from(ssm_bits) & 0b11) << 29;
    Arinc429Word::from_u32(raw).with_correct_parity()
}

// ---------------------------------------------------------------------------
// BCD — handbook worked example (§2.4.5.1)
// ---------------------------------------------------------------------------

#[test]
fn bcd_dme_distance_generalized_word_format() {
    // §2.4.5.1, "Generalized BCD Word Format" / DME DISTANCE figure.
    // Characters MSD->LSD = 2 5 7 8 6, decoded from these on-wire bits:
    //   MSD (bits 27-29, weights 4 2 1): bit 28 set            -> 2
    //   #2  (bits 23-26, weights 8 4 2 1): bits 25, 23 set     -> 5
    //   #3  (bits 19-22, weights 8 4 2 1): bits 21, 20, 19 set -> 7
    //   #4  (bits 15-18, weights 8 4 2 1): bit 18 set          -> 8
    //   LSD (bits 11-14, weights 8 4 2 1): bits 13, 12 set     -> 6
    //   SDI (bits 9-10) = 00; label (bits 1-8): bits 1, 8 set.
    //   SSM (bits 30-31) = 00 -> Plus.
    let word = from_on_wire_bits(&[28, 25, 23, 21, 20, 19, 18, 13, 12, 8, 1]);

    let v = bcd::decode_raw(word).expect("valid BCD digits");
    assert_eq!(v.digits, [2, 5, 7, 8, 6]);
    assert_eq!(v.num_digits, 5);
    assert_eq!(v.value, 25_786);
    assert_eq!(v.ssm, Ssm::Plus);
    assert!(!v.negative);

    // The figure's label bits decode to conventional octal 201.
    assert_eq!(word.label(), 0o201);
    assert_eq!(word.sdi(), 0);

    // Engineering value with a 0.01-nmi least-significant digit weight.
    let def = ParameterDef::new(WordKind::Bcd, 29, 11, 0.01, true, Some("nmi")).unwrap();
    let ev = bcd::decode(word, &def).unwrap();
    assert!((ev.value - 257.86).abs() < 1e-9);
    assert_eq!(ev.units, Some("nmi"));
    assert!(ev.is_valid());
}

#[test]
fn bcd_negative_and_blank_digit() {
    // Minus sign via SSM 0b11; digits 0 0 0 0 9 -> value 9, negative.
    // LSD = 9 at bits 11-14 (1001 -> bits 14 and 11), SSM bits 30, 31.
    let word = from_on_wire_bits(&[14, 11, 31, 30]);
    let v = bcd::decode_raw(word).unwrap();
    assert_eq!(v.value, 9);
    assert_eq!(v.ssm, Ssm::Minus);
    assert!(v.negative);

    // Blank digit 1111 in the LSD group (bits 11-14) must error, never panic.
    let blank = from_on_wire_bits(&[14, 13, 12, 11]);
    assert!(bcd::decode_raw(blank).is_err());
}

#[test]
fn bcd_functional_test_status_propagates() {
    // SSM 0b10 = Functional Test for BCD (§2.4.5.1).
    let word = from_on_wire_bits(&[11, 31]); // LSD=1, SSM bit31 set
    let v = bcd::decode_raw(word).unwrap();
    assert_eq!(v.ssm, Ssm::FunctionalTest);
    let def = ParameterDef::new(WordKind::Bcd, 29, 11, 1.0, true, None).unwrap();
    let ev = bcd::decode(word, &def).unwrap();
    // Functional-test data is structurally valid (present), per our policy.
    assert_eq!(ev.validity, Validity::Valid);
}

// ---------------------------------------------------------------------------
// BNR — first-principles round trips (§2.4.5.2, §2.4.6)
// ---------------------------------------------------------------------------

#[test]
fn bnr_semicircle_angle_round_trip() {
    // Angular parameter: +1 semicircle = 180 deg full scale, 18 magnitude
    // bits (11-28), sign in bit 29. resolution = 180 / 2^18 deg/LSB (§2.4.6).
    let def = ParameterDef::bnr_from_max(28, 11, 180.0, Some("deg")).unwrap();
    let res = 180.0_f64 / f64::from(1u32 << 18);

    // MSB (bit 28) = half full scale = 90 deg (§2.4.6).
    let half = encode_bnr(&def, 1 << 17, 0b11);
    assert!((bnr::decode(half, &def).unwrap().value - 90.0).abs() < 1e-9);

    // Round-trip a spread of signed field values back through resolution.
    for &field in &[0i32, 1, -1, 12_345, -12_345, (1 << 17) - 1, -(1 << 17)] {
        let word = encode_bnr(&def, field, 0b11);
        let decoded = bnr::decode_value(word, &def).unwrap();
        assert_eq!(decoded.signed_field, field, "field {field} round-trip");
        let ev = bnr::decode(word, &def).unwrap();
        let expected = f64::from(field) * res;
        assert!(
            (ev.value - expected).abs() < 1e-9,
            "value {field} round-trip"
        );
    }
}

#[test]
fn bnr_altitude_two_complement() {
    // Altitude: 1 ft/LSB, 17 magnitude bits (12-28), sign bit 29 (§2.4.6).
    let def = ParameterDef::bnr_with_resolution(28, 12, 1.0, Some("ft")).unwrap();

    // +50000 ft.
    let word = encode_bnr(&def, 50_000, 0b11);
    let ev = bnr::decode(word, &def).unwrap();
    assert!((ev.value - 50_000.0).abs() < 1e-9);
    assert_eq!(ev.units, Some("ft"));

    // -1000 ft via two's complement.
    let word = encode_bnr(&def, -1_000, 0b11);
    let ev = bnr::decode(word, &def).unwrap();
    assert!((ev.value + 1_000.0).abs() < 1e-9);
    assert!(bnr::decode_value(word, &def).unwrap().negative);
}

#[test]
fn bnr_raw_field_is_19_bit_twos_complement() {
    // decode_raw treats bits 11-29 as one 19-bit two's-complement integer.
    // All 19 bits set -> -1; sign bit (29) alone -> -2^18.
    let all_ones = from_on_wire_bits(&(11u8..=29).collect::<Vec<_>>());
    assert_eq!(bnr::decode_raw(all_ones).signed_field, -1);

    let sign_only = from_on_wire_bits(&[29]);
    assert_eq!(bnr::decode_raw(sign_only).signed_field, -(1 << 18));

    let one = from_on_wire_bits(&[11]);
    assert_eq!(bnr::decode_raw(one).signed_field, 1);
}

#[test]
fn bnr_no_computed_data_marks_invalid() {
    let def = ParameterDef::bnr_from_max(28, 11, 180.0, None).unwrap();
    // SSM 0b01 = No Computed Data for BNR (§2.4.5.2).
    let word = encode_bnr(&def, 1 << 16, 0b01);
    let ev = bnr::decode(word, &def).unwrap();
    assert_eq!(ev.ssm, Ssm::NoComputedData);
    assert_eq!(ev.validity, Validity::Invalid);
    assert!(!ev.is_valid());
}

// ---------------------------------------------------------------------------
// Discrete (§2.4.5.3)
// ---------------------------------------------------------------------------

#[test]
fn discrete_field_extraction() {
    // Pack 0b1011 into bits 11-14 and a single flag at bit 20.
    let word = from_on_wire_bits(&[14, 12, 11, 20]);
    let nibble = discrete::extract(word, 11, 14).unwrap();
    assert_eq!(nibble.bits, 0b1011);
    assert_eq!(nibble.ssm, Ssm::NormalOperation);
    assert_eq!(nibble.validity(), Validity::Valid);

    assert!(discrete::bit(word, 20).unwrap());
    assert!(!discrete::bit(word, 15).unwrap());

    // Out-of-range spans error rather than panic.
    assert!(discrete::extract(word, 10, 12).is_err());
    assert!(discrete::extract(word, 11, 30).is_err());
}

// ---------------------------------------------------------------------------
// SSM decode tables for all three kinds (§2.4.5) + validity propagation
// ---------------------------------------------------------------------------

#[test]
fn ssm_tables_for_all_kinds() {
    // BNR (§2.4.5.2)
    assert_eq!(Ssm::from_bits(WordKind::Bnr, 0b00), Ssm::FailureWarning);
    assert_eq!(Ssm::from_bits(WordKind::Bnr, 0b01), Ssm::NoComputedData);
    assert_eq!(Ssm::from_bits(WordKind::Bnr, 0b10), Ssm::FunctionalTest);
    assert_eq!(Ssm::from_bits(WordKind::Bnr, 0b11), Ssm::NormalOperation);
    // BCD (§2.4.5.1)
    assert_eq!(Ssm::from_bits(WordKind::Bcd, 0b00), Ssm::Plus);
    assert_eq!(Ssm::from_bits(WordKind::Bcd, 0b11), Ssm::Minus);
    // Discrete (§2.4.5.3)
    assert_eq!(
        Ssm::from_bits(WordKind::Discrete, 0b00),
        Ssm::NormalOperation
    );
    assert_eq!(
        Ssm::from_bits(WordKind::Discrete, 0b11),
        Ssm::FailureWarning
    );

    // Validity: NoComputedData and FailureWarning are the only invalid states.
    assert_eq!(Validity::from_ssm(Ssm::NormalOperation), Validity::Valid);
    assert_eq!(Validity::from_ssm(Ssm::FunctionalTest), Validity::Valid);
    assert_eq!(Validity::from_ssm(Ssm::Plus), Validity::Valid);
    assert_eq!(Validity::from_ssm(Ssm::Minus), Validity::Valid);
    assert_eq!(Validity::from_ssm(Ssm::NoComputedData), Validity::Invalid);
    assert_eq!(Validity::from_ssm(Ssm::FailureWarning), Validity::Invalid);
}
