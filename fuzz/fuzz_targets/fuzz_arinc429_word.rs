//! Fuzz target for the ARINC 429 word codec (§2.1.4, §2.4.5, §2.4.6).
//!
//! Asserts the no-panic library contract: building an `Arinc429Word` from any
//! 4-byte window of arbitrary input and exercising every accessor plus the
//! parity helpers must never panic, overflow, or hang. It also checks the
//! parity invariant: `with_correct_parity()` must always yield a word whose
//! `check_parity()` is `true`.

#![no_main]

use arinc_429::Arinc429Word;
use arinc_429::ssm::{Ssm, WordKind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }

    // Build a word from every 4-byte window so a single input exercises many
    // bit patterns.
    for window in data.windows(4) {
        let bytes = [window[0], window[1], window[2], window[3]];
        let word = Arinc429Word::from_le_bytes(bytes);

        // Every accessor must be infallible and panic-free.
        let _ = word.raw();
        let _ = word.label();
        let _ = word.raw_label_bits();
        let _ = word.sdi();
        let _ = word.data_field();
        let _ = word.sign_bit();
        let _ = word.ssm_bits();
        let _ = word.parity_bit();
        let _ = word.check_parity();
        assert_eq!(word.to_le_bytes(), bytes, "le-bytes round-trip mismatch");
        assert_eq!(Arinc429Word::from_u32(word.raw()), word, "u32 round-trip");

        // SSM interpretation is infallible for every kind and bit pattern.
        for kind in [WordKind::Bnr, WordKind::Bcd, WordKind::Discrete] {
            let _: Ssm = Ssm::from_bits(kind, word.ssm_bits());
        }

        // Parity invariant: forcing correct parity always yields odd parity
        // and leaves the lower 31 bits untouched.
        let fixed = word.with_correct_parity();
        assert!(fixed.check_parity(), "with_correct_parity must yield odd parity");
        assert_eq!(
            fixed.raw() & 0x7FFF_FFFF,
            word.raw() & 0x7FFF_FFFF,
            "with_correct_parity must preserve lower 31 bits"
        );

        let mut in_place = word;
        in_place.set_correct_parity();
        assert_eq!(in_place, fixed, "set_correct_parity must match with_correct_parity");
    }
});
